#!/usr/bin/env python3
"""Verify v2 CategoryTaxonomy and RBAC seed submission against the owned stack."""
import argparse
import base64
import json
import os
from pathlib import Path
import subprocess
import time
import urllib.error
import urllib.request
import uuid

from integration_readiness import wait_for_namespace_ready

ROOT = Path(__file__).resolve().parent.parent
CLI = ROOT / "target/debug/gs"
RBAC_ARCHIVE_DIGEST = "sha256:1836d8903b4bbabff432c0050feb1c3db2378e084784871f2ab7c4b2357e2a4f"
RBAC_GROUP = "system:group:demo-readers"


def fail(message):
    raise RuntimeError(message)


def graphql(endpoint, token, query, variables):
    request = urllib.request.Request(
        endpoint,
        json.dumps({"query": query, "variables": variables}).encode(),
        {
            "Content-Type": "application/json",
            "Authorization": "Bearer " + token,
        },
    )
    try:
        with urllib.request.urlopen(request, timeout=20) as response:
            result = json.load(response)
    except urllib.error.HTTPError as error:
        fail(f"GraphQL HTTP request failed with status {error.code}")
    errors = result.get("errors", [])
    if errors:
        details = sorted(
            "{}: {}".format(
                error.get("extensions", {}).get("code", "UNKNOWN"),
                error.get("message", "no message")[:300],
            )
            for error in errors
        )
        fail("GraphQL returned error(s): " + "; ".join(details))
    data = result.get("data")
    if not isinstance(data, dict):
        fail("GraphQL returned no data object")
    return data


def cli_command(config, credential, args, timeout=600):
    command = [
        str(CLI),
        "--config",
        str(config),
        "--credential-file",
        str(credential),
        "--non-interactive",
        "-o",
        "json",
        *args,
    ]
    result = subprocess.run(
        command, cwd=ROOT, check=False, capture_output=True, text=True, timeout=timeout
    )
    if result.returncode:
        diagnostic = result.stderr[-4000:].strip()
        fail(f"gs exited {result.returncode}: {diagnostic}")
    try:
        output = json.loads(result.stdout)
    except json.JSONDecodeError:
        fail("gs returned invalid JSON output")
    return output.get("data", output)


def assert_partial_local_preview(preview):
    expected = {
        "planOnly": True,
        "dryRun": True,
        "submission": "not-submitted",
        "previewCompleteness": "partial-local-only",
        "importSafety": "not-established",
        "targetComparison": "not-performed",
        "targetIdentity": "not-checked",
        "targetCapability": "not-verified",
        "identityBinding": "not-verified",
        "authorization": "not-reviewed",
        "permissionReview": "not-performed",
        "conflicts": "not-checked",
        "deploymentQualification": "not-checked",
        "groupMembership": "not-inferred",
    }
    if any(preview.get(key) != value for key, value in expected.items()):
        fail("v2 dry-run did not disclose its local-only, unverified status")


def list_categories(endpoint, token, namespace):
    query = (
        "query SeedV2ActualCategories($namespace:String!,$first:Int!,$after:String){"
        "categories(namespace:$namespace,first:$first,after:$after){"
        "edges{node{metadata{name} spec{title parentRef{name}}}}"
        "pageInfo{hasNextPage endCursor}}}"
    )
    after = None
    records = {}
    while True:
        data = graphql(
            endpoint,
            token,
            query,
            {"namespace": namespace, "first": 100, "after": after},
        )
        connection = data["categories"]
        for edge in connection["edges"]:
            node = edge["node"]
            records[node["metadata"]["name"]] = node
        if not connection["pageInfo"]["hasNextPage"]:
            return records
        after = connection["pageInfo"]["endCursor"]
        if not after:
            fail("Category pagination returned no next cursor")


def read_rbac_resource(endpoint, token, namespace, resource):
    name = resource["name"]
    if resource["kind"] == "Role":
        field = "role"
        query = (
            "query SeedV2ActualRole($by:RoleBy!){role(by:$by){apiVersion kind "
            "metadata{name namespace uid resourceVersion} "
            "spec{rules{resources verbs resourceNames when{token "
            "attribute{attr op value values}}}}}}"
        )
    else:
        field = "roleBinding"
        query = (
            "query SeedV2ActualRoleBinding($by:RoleBindingBy!){roleBinding(by:$by){"
            "apiVersion kind metadata{name namespace uid resourceVersion} "
            "spec{roleRef{kind name} subjects{kind name}}}}"
        )
    data = graphql(
        endpoint,
        token,
        query,
        {"by": {"namespacePath": {"namespace": namespace, "name": name}}},
    )
    value = data.get(field)
    if not isinstance(value, dict):
        fail(f"Public read did not return {resource['kind']} {name}")
    if value["metadata"]["name"] != name or value["metadata"]["namespace"] != namespace:
        fail(f"Public read returned the wrong identity for {resource['kind']} {name}")
    return value


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--categories-only",
        action="store_true",
        help="run only the CategoryTaxonomy interruption/resume/readback scenario",
    )
    args = parser.parse_args()
    required_env = (
        "GITSTORE_CI_STATE",
        "GITSTORE_IMAGE_CONFIG",
        "GITSTORE_IMAGE_CREDENTIAL",
        "GITSTORE_IMAGE_PASSWORD",
        "GITSTORE_IMAGE_GIT_URL",
    )
    if not args.categories_only:
        required_env += ("GITSTORE_IMAGE_RBAC_V2_ARCHIVE",)
    missing = [key for key in required_env if not os.environ.get(key)]
    if missing:
        fail("Missing integration environment: " + ", ".join(missing))
    if not CLI.is_file():
        fail("Build target/debug/gs before running the --seed-v2 integration lane")

    owned_state = Path(os.environ["GITSTORE_CI_STATE"])
    root = owned_state / "seed-v2"
    root.mkdir(mode=0o700)
    source_config = Path(os.environ["GITSTORE_IMAGE_CONFIG"])
    config = root / "cli.toml"
    contents = source_config.read_text()
    if "gitstore-alpha9-2026-11-05" not in contents:
        fail("Expected the integration runner's alpha.9 profile to upgrade explicitly")
    config.write_text(contents.replace(
        "gitstore-alpha9-2026-11-05", "gitstore-alpha12-2026-11-26"
    ))
    config.chmod(0o600)
    credential = Path(os.environ["GITSTORE_IMAGE_CREDENTIAL"])
    token = credential.read_text().strip()
    password = Path(os.environ["GITSTORE_IMAGE_PASSWORD"]).read_text().strip()
    git_url = os.environ["GITSTORE_IMAGE_GIT_URL"]
    rbac_archive = None
    if not args.categories_only:
        rbac_archive = Path(os.environ["GITSTORE_IMAGE_RBAC_V2_ARCHIVE"])
        if not rbac_archive.is_absolute() or not rbac_archive.is_file():
            fail("GITSTORE_IMAGE_RBAC_V2_ARCHIVE must name an existing absolute archive")
    source_namespace = "gs-m1-ci"
    git_base = git_url.rsplit(f"/{source_namespace}/", 1)[0]
    endpoint = next(
        line.split('"', 2)[1]
        for line in config.read_text().splitlines()
        if line.startswith('endpoint = "')
    )

    namespace = "gs-v2-" + uuid.uuid4().hex[:12]
    graphql(
        endpoint,
        token,
        "mutation SeedV2Namespace($input:CreateNamespaceInput!){"
        "createNamespace(input:$input){namespace{id}}}",
        {
            "input": {
                "apiVersion": "gitstore.dev/v1beta1",
                "kind": "Namespace",
                "metadata": {"name": namespace},
                "spec": {"title": "Disposable v2 seed test", "tier": "ORGANIZATION"},
            }
        },
    )
    wait_for_namespace_ready(
        lambda query, variables: graphql(endpoint, token, query, variables),
        namespace,
    )

    auth = base64.b64encode(("admin:" + password).encode()).decode()
    system_url = (
        f"{git_base}/{namespace}/gitstore-system.git/info/refs"
        "?service=git-upload-pack"
    )
    deadline = time.monotonic() + 120
    system_refs = b""
    last_status = None
    while True:
        request = urllib.request.Request(system_url, headers={"Authorization": "Basic " + auth})
        try:
            with urllib.request.urlopen(request, timeout=10) as response:
                if response.status == 200:
                    system_refs = response.read()
                    break
        except urllib.error.HTTPError as error:
            last_status = error.code
            if error.code in (401, 403):
                fail("Synthetic Git credentials were rejected")
            if error.code not in (404, 409, 503):
                fail(f"System Git repository check failed with HTTP {error.code}")
        if time.monotonic() >= deadline:
            suffix = f" (last HTTP {last_status})" if last_status else ""
            fail("Namespace system Git repository did not become available" + suffix)
        time.sleep(0.5)

    if b"refs/heads/" not in system_refs:
        bootstrap_env = os.environ.copy()
        bootstrap_env["GITSTORE_SEED_V2_NAMESPACE"] = namespace
        bootstrap_env["GITSTORE_SEED_V2_GIT_BASE"] = git_base
        subprocess.run(
            [
                "cargo", "test", "--locked", "-p", "gs", "--test", "seed_v2_bootstrap", "--",
                "--ignored", "--exact",
                "initializes_empty_system_repository_with_public_git",
                "--nocapture",
            ],
            cwd=ROOT,
            env=bootstrap_env,
            check=True,
            timeout=300,
        )
        request = urllib.request.Request(system_url, headers={"Authorization": "Basic " + auth})
        with urllib.request.urlopen(request, timeout=10) as response:
            system_refs = response.read()
        if b"refs/heads/main" not in system_refs:
            fail("Public Git initialization did not create the system repository main branch")

    graphql(
        endpoint,
        token,
        "mutation SeedV2Repository($input:CreateRepositoryInput!){"
        "createRepository(input:$input){repository{id}}}",
        {
            "input": {
                "apiVersion": "gitstore.dev/v1beta1",
                "kind": "Repository",
                "metadata": {"namespace": namespace, "name": "catalog"},
                "spec": {
                    "defaultBranch": "main",
                    "visibility": "PRIVATE",
                    "storageClass": "standard",
                },
            }
        },
    )
    repo_url = f"{git_base}/{namespace}/catalog.git/info/refs?service=git-upload-pack"
    deadline = time.monotonic() + 120
    while True:
        request = urllib.request.Request(repo_url, headers={"Authorization": "Basic " + auth})
        try:
            with urllib.request.urlopen(request, timeout=10) as response:
                if response.status == 200:
                    break
        except urllib.error.HTTPError as error:
            if error.code in (401, 403):
                fail("Synthetic Git credentials were rejected")
            if error.code not in (404, 409, 503):
                fail(f"Repository Git check failed with HTTP {error.code}")
        if time.monotonic() >= deadline:
            fail("Disposable repository storage did not become available")
        time.sleep(0.5)

    category_state = root / "category-state"
    category_args = [
        "--namespace", namespace,
        "--repository", "catalog",
        "--ref", "main",
        "--timeout", "240s",
        "seed",
        "--state-dir", str(category_state),
        "--author-name", "Synthetic seed operator",
        "--author-email", "seed-operator@example.invalid",
        "--batch-size", "10",
    ]
    category_plan = cli_command(config, credential, [*category_args, "--dry-run"])
    assert_partial_local_preview(category_plan)
    expected_categories = {
        item["name"]
        for item in category_plan["resourcePlan"]
        if item["kind"] == "CategoryTaxonomy"
    }
    if not expected_categories or len(expected_categories) != category_plan["resources"]:
        fail("Default v2 starter plan did not contain only CategoryTaxonomy resources")
    if category_plan["requirements"].get("groups", []):
        fail("Default CategoryTaxonomy starter unexpectedly declares Groups")

    process = subprocess.Popen(
        [
            str(CLI), "--config", str(config), "--credential-file", str(credential),
            "--non-interactive", "-o", "json", *category_args,
        ],
        cwd=ROOT,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    )
    receipt_path = category_state / "receipt.json"
    deadline = time.monotonic() + 240
    interrupted = False
    while time.monotonic() < deadline:
        if receipt_path.is_file():
            try:
                receipt = json.loads(receipt_path.read_text())
                submitted = receipt.get("submitted", 0)
                total_batches = len(receipt.get("batches", []))
                if submitted > 0 and submitted < total_batches:
                    process.kill()
                    process.communicate(timeout=10)
                    interrupted = True
                    break
            except (OSError, json.JSONDecodeError):
                pass
        if process.poll() is not None:
            stdout, stderr = process.communicate()
            fail(
                "Category seed ended before an interruptible receipt checkpoint "
                f"(exit {process.returncode}): {stderr[-3000:] or stdout[-1000:]}"
            )
        time.sleep(0.02)
    if not interrupted:
        process.kill()
        process.communicate(timeout=10)
        fail("Category seed did not reach an interruptible accepted-batch checkpoint")

    category_resume = cli_command(config, credential, [*category_args, "--resume"])
    if (
        category_resume.get("submission") != "accepted"
        or category_resume.get("materialization") != "observed"
        or category_resume.get("newPushes", 0) <= 0
    ):
        fail("Category resume did not submit and observe the remaining batches")
    category_rerun = cli_command(config, credential, [*category_args, "--resume"])
    if (
        category_rerun.get("newPushes") != 0
        or category_rerun.get("revision") != category_resume.get("revision")
    ):
        fail("Exact CategoryTaxonomy resume was not a zero-push rerun")
    actual_categories = list_categories(endpoint, token, namespace)
    if set(actual_categories) != expected_categories:
        fail("Public CategoryTaxonomy names differ from the verified starter inventory")
    if any(not item.get("spec", {}).get("title") for item in actual_categories.values()):
        fail("Public CategoryTaxonomy readback is missing expected title fields")
    print(
        "PASS: CategoryTaxonomy interrupted submission, resume, zero-push rerun, "
        "and public readback.",
        flush=True,
    )
    if args.categories_only:
        return

    rbac_state = root / "rbac-state"
    rbac_args = [
        "--namespace", namespace,
        "--timeout", "120s",
        "seed",
        "--state-dir", str(rbac_state),
        "--archive", str(rbac_archive),
        "--expected-archive-digest", RBAC_ARCHIVE_DIGEST,
        "--attest-group", RBAC_GROUP,
    ]
    rbac_plan = cli_command(config, credential, [*rbac_args, "--dry-run"])
    assert_partial_local_preview(rbac_plan)
    required_groups = rbac_plan["requirements"].get("groups", [])
    if required_groups != [RBAC_GROUP]:
        fail("V2 RBAC archive's required Group identifiers differ from reviewed expectation: "
             + repr(required_groups))
    attestation = rbac_plan["groupAttestation"]
    if attestation.get("status") != "operator-attested-not-server-verified":
        fail("RBAC preview did not label the exact Group acknowledgement accurately")
    if attestation.get("serverVerified") is not False:
        fail("RBAC preview incorrectly claims server-verified Group membership")
    resources = rbac_plan["resourcePlan"]
    roles = [item for item in resources if item["kind"] == "Role"]
    bindings = [item for item in resources if item["kind"] == "RoleBinding"]
    if not roles or not bindings:
        fail("Pinned RBAC package did not include both Role and RoleBinding resources")

    probe_name = "seed-v2-probe-" + uuid.uuid4().hex[:10]
    try:
        probe = graphql(
            endpoint,
            token,
            "mutation SeedV2RoleProbe($input:CreateRoleInput!){"
            "createRole(input:$input){role{metadata{name namespace}}}}",
            {
                "input": {
                    "apiVersion": "rbac.authorization.gitstore.dev/v1beta1",
                    "kind": "Role",
                    "metadata": {"name": probe_name, "namespace": namespace},
                    "spec": {
                        "rules": [
                            {"resources": ["repository/contents"], "verbs": ["read"]}
                        ]
                    },
                }
            },
        )
    except RuntimeError as error:
        if "AUTHORIZATION_UNAVAILABLE" in str(error):
            fail(
                "RBAC submission is unavailable on this target: public Role creation "
                "returned AUTHORIZATION_UNAVAILABLE (dynamic authorization is unavailable)"
            )
        raise
    if probe["createRole"]["role"]["metadata"]["name"] != probe_name:
        fail("Public GraphQL Role-write preflight returned the wrong resource")
    print("Public GraphQL Role-write preflight passed.", flush=True)

    try:
        rbac_result = cli_command(config, credential, rbac_args)
    except RuntimeError as error:
        if '"submission":"unknown"' not in str(error):
            raise
        print(
            "RBAC mutation response was uncertain; reconciling its receipt by public reads "
            "before any possible retry.",
            flush=True,
        )
        rbac_result = cli_command(config, credential, [*rbac_args, "--resume"])
    if (
        rbac_result.get("groupAttestation", {}).get("status")
        != "operator-attested-not-server-verified"
        or rbac_result.get("groupAttestation", {}).get("serverVerified") is not False
    ):
        fail("RBAC submission did not preserve the operator-attestation boundary")
    if set(rbac_result.get("resources", {}).values()) != {"observed-match"}:
        fail("RBAC submission did not publicly observe every imported resource")
    role_values = {
        item["name"]: read_rbac_resource(endpoint, token, namespace, item)
        for item in roles
    }
    binding_values = {
        item["name"]: read_rbac_resource(endpoint, token, namespace, item)
        for item in bindings
    }
    if any(not role["spec"].get("rules") for role in role_values.values()):
        fail("Public Role readback does not contain its imported rules")
    for binding in binding_values.values():
        subjects = binding["spec"].get("subjects", [])
        if not any(
            subject.get("kind") == "GROUP" and subject.get("name") == RBAC_GROUP
            for subject in subjects
        ):
            fail("Public RoleBinding readback differs from the attested Group subject")
        if binding["spec"]["roleRef"]["name"] not in role_values:
            fail("Public RoleBinding readback does not reference an imported Role")

    resumed_rbac = cli_command(config, credential, [*rbac_args, "--resume"])
    if set(resumed_rbac.get("resources", {}).values()) != {"observed-match"}:
        fail("RBAC resume did not reconcile the publicly matching resources")
    resumed_roles = {
        item["name"]: read_rbac_resource(endpoint, token, namespace, item)
        for item in roles
    }
    resumed_bindings = {
        item["name"]: read_rbac_resource(endpoint, token, namespace, item)
        for item in bindings
    }
    if role_values != resumed_roles or binding_values != resumed_bindings:
        fail("RBAC resume changed resources instead of reconciling existing matches")

    print(
        "PASS: disposable latest-image deployment; CategoryTaxonomy interruption/resume "
        f"and {len(actual_categories)} public reads; RBAC Role/RoleBinding submission, "
        "attestation, public readback and zero-change resume. Group membership/existence "
        "was not tested or claimed."
    )


if __name__ == "__main__":
    main()
