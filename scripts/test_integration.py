"""Run CLI acceptance checks against an isolated GitStore deployment."""
import json
import argparse
import os
from pathlib import Path
import secrets
import shutil
import subprocess
import sys
import tempfile
import time
import urllib.request
import uuid

from integration_readiness import wait_for_namespace_ready

ROOT = Path(__file__).resolve().parent.parent
FIXTURE = ROOT / 'tests/integration'
IMAGES = [f'ghcr.io/gitstore-dev/{name}:latest' for name in
          ('api', 'git-service', 'controller-manager')]


def validate_latest_git_service_probe(compose, env):
    configured = subprocess.run(
        [*compose, 'config', '--format', 'json'],
        cwd=ROOT,
        check=True,
        capture_output=True,
        text=True,
        env=env,
    )
    services = json.loads(configured.stdout)['services']
    git_service = services['git-service']
    if not git_service.get('healthcheck', {}).get('disable'):
        raise RuntimeError('latest git-service must not run an in-image shell healthcheck')

    probe = services.get('git-service-probe')
    expected_probe = ['CMD', 'nc', '-z', '-w', '1', 'git-service', '50051']
    if not probe or probe.get('healthcheck', {}).get('test') != expected_probe:
        raise RuntimeError('latest git-service must use the verified shell-free Alpine TCP probe')
    if probe.get('image') != 'alpine:3.23.3':
        raise RuntimeError('latest git-service readiness probe must use the pinned Alpine helper image')

    dependencies = services['api'].get('depends_on', {})
    if dependencies.get('git-service', {}).get('condition') != 'service_started':
        raise RuntimeError('latest API must not wait for an in-image git-service healthcheck')
    if dependencies.get('git-service-probe', {}).get('condition') != 'service_healthy':
        raise RuntimeError('latest API must wait for the external git-service TCP probe')


def start_integration_services(dc, run, timeout=180):
    dc('up', '--detach', 'api', 'controller-manager')
    deadline = time.monotonic() + timeout
    states = {}
    while True:
        ready = True
        for service in ('api', 'controller-manager'):
            container = dc('ps', '--quiet', service, capture_output=True, text=True).stdout.strip()
            if not container:
                states[service] = 'not created'
                ready = False
                continue
            state = run(
                [
                    'docker', 'inspect', '--format',
                    '{{.State.Status}}|{{if .State.Health}}{{.State.Health.Status}}{{else}}none{{end}}',
                    container,
                ],
                capture_output=True,
                text=True,
            ).stdout.strip()
            states[service] = state
            if state.startswith(('exited|', 'dead|')):
                raise RuntimeError(f'{service} exited before becoming healthy ({state})')
            if state == 'running|unhealthy':
                raise RuntimeError(f'{service} became unhealthy before readiness')
            if state != 'running|healthy':
                ready = False
        if ready:
            return
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            raise RuntimeError(f'integration services did not become healthy: {states}')
        time.sleep(min(1, remaining))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--alpha9', action='store_true', help='require pinned shipped alpha.9 image identities')
    parser.add_argument('--seed', action='store_true', help='also qualify v0.1.0 starter seeding and resume against owned latest images')
    parser.add_argument('--seed-v2-categories', action='store_true', help='verify v2 CategoryTaxonomy submission/resume against published latest images')
    parser.add_argument('--seed-v2', action='store_true', help='also verify v2 seed submission/resume using a locally built GitStore API image')
    args = parser.parse_args()
    if args.seed and args.alpha9:
        parser.error('--seed requires the namespace-inference alpha.12 contract, not alpha.9')
    if (args.seed_v2 or args.seed_v2_categories) and args.alpha9:
        parser.error('v2 seed checks require the namespace-inference alpha.12 contract, not alpha.9')
    if args.seed_v2:
        archive = os.environ.get('GITSTORE_IMAGE_RBAC_V2_ARCHIVE')
        if not archive or not Path(archive).is_absolute() or not Path(archive).is_file():
            parser.error('--seed-v2 requires GITSTORE_IMAGE_RBAC_V2_ARCHIVE to name an existing absolute v2 RBAC archive')
        api_image = os.environ.get('GITSTORE_CI_API_IMAGE')
        api_revision = os.environ.get('GITSTORE_CI_API_REVISION')
        if not api_image or not api_revision:
            parser.error('--seed-v2 requires a locally built GITSTORE_CI_API_IMAGE and its exact GITSTORE_CI_API_REVISION')
    pinned = json.loads((FIXTURE / 'alpha9-images.json').read_text()) if args.alpha9 else None
    with tempfile.TemporaryDirectory(prefix='gs-images-') as directory:
        state = Path(directory)
        state.chmod(0o700)
        (state / 'config').mkdir()
        password = secrets.token_urlsafe(32)
        sensitive = [password]

        def protected(path, value):
            path.touch(mode=0o600)
            path.write_text(value)

        protected(state / 'admin-password', password)
        config = (FIXTURE / 'gitstore.toml').read_text()
        if not pinned:
            config = config.replace('[api.auth.jwt]', '[api.auth.static_users.jwt]')
        if args.seed_v2:
            local_provider = '[api.auth.authz]\nprovider = "rbac-local"\n'
            opa_provider = (
                '[api.auth.authz]\nprovider = "opa"\n'
                '[api.auth.opa]\n'
                'writes_enabled = true\n'
                'initial_admin_subject = "admin"\n'
            )
            if local_provider not in config:
                raise RuntimeError('integration config did not contain the expected rbac-local provider')
            config = config.replace(local_provider, opa_provider, 1)
        for marker in ('__CI_JWT_SECRET__', '__CI_HMAC_SECRET__'):
            secret = secrets.token_hex(32)
            sensitive.append(secret)
            config = config.replace(marker, secret)
        protected(state / 'config/gitstore.toml', config)
        if not pinned:
            # The runtime uses UID 65532. The parent temporary directory remains
            # private on the host; only the explicitly mounted config is readable.
            (state / 'config/gitstore.toml').chmod(0o644)
        shutil.copyfile(FIXTURE / 'policy.yaml', state / 'config/policy.yaml')
        env = dict(os.environ, GITSTORE_CI_STATE=str(state))
        if pinned:
            for service, variable in [('api', 'API'), ('git-service', 'GIT'), ('controller-manager', 'CONTROLLER')]:
                env['GITSTORE_CI_' + variable + '_IMAGE'] = pinned['images'][service]
        elif args.seed_v2:
            for name in ('GIT', 'CONTROLLER'):
                env.pop('GITSTORE_CI_' + name + '_IMAGE', None)
        else:
            # The normal compatibility lane must not inherit a caller's override.
            for name in ('API', 'GIT', 'CONTROLLER'):
                env.pop('GITSTORE_CI_' + name + '_IMAGE', None)
        compose = ['docker', 'compose', '--ansi', 'never', '--project-name',
                   'gs-cli-ci-' + uuid.uuid4().hex[:12], '--file', str(FIXTURE / 'compose.yml')]
        if not pinned:
            compose.extend(['--file', str(FIXTURE / 'compose-latest.yml')])

        def run(args, **kwargs):
            timeout = kwargs.pop('timeout', 300)
            return subprocess.run(args, cwd=ROOT, env=env, check=True, timeout=timeout, **kwargs)

        def dc(*args, **kwargs):
            return run([*compose, *args], **kwargs)

        def redact(value):
            for secret in sensitive:
                value = value.replace(secret, '[REDACTED]')
            return value

        failed = False
        proxy = None
        try:
            dc('config', '--quiet')
            if not pinned:
                validate_latest_git_service_probe(compose, env)
            if args.seed_v2:
                for image in (IMAGES[1], IMAGES[2], 'alpine:3.23.3'):
                    run(['docker', 'pull', image])
            else:
                dc('pull', '--policy', 'always')
            if not pinned:
                # The shell helper services use the exact API binary selected for
                # this run; the API service image remains the configured runtime image.
                api_source = os.environ.get('GITSTORE_CI_API_IMAGE', IMAGES[0]) if args.seed_v2 else IMAGES[0]
                container = run(['docker', 'create', api_source], capture_output=True, text=True).stdout.strip()
                try:
                    run(['docker', 'cp', container + ':/app/api', str(state / 'api')])
                finally:
                    run(['docker', 'rm', container], stdout=subprocess.DEVNULL)
            if pinned:
                images_to_check = list(pinned['images'].values())
            elif args.seed_v2:
                images_to_check = [
                    os.environ['GITSTORE_CI_API_IMAGE'],
                    IMAGES[1],
                    IMAGES[2],
                ]
            else:
                images_to_check = IMAGES
            for image in images_to_check:
                # Record moving-tag provenance, without dumping container environment.
                run(['docker', 'image', 'inspect', '--format',
                     '{{json .RepoDigests}} revision={{index .Config.Labels "org.opencontainers.image.revision"}}', image])
                if pinned:
                    revision = run(['docker', 'image', 'inspect', '--format',
                        '{{index .Config.Labels "org.opencontainers.image.revision"}}', image], capture_output=True, text=True).stdout.strip()
                    if revision != pinned['sourceRevision']:
                        raise RuntimeError('pinned image source revision label mismatch; refusing conformance startup')
                elif args.seed_v2 and image == os.environ['GITSTORE_CI_API_IMAGE']:
                    revision = run(['docker', 'image', 'inspect', '--format',
                        '{{index .Config.Labels "org.opencontainers.image.revision"}}', image], capture_output=True, text=True).stdout.strip()
                    if revision != os.environ['GITSTORE_CI_API_REVISION']:
                        raise RuntimeError('local API image source revision label mismatch; refusing v2 seed startup')
            start_integration_services(dc, run)

            def endpoint(port):
                address = dc('port', 'api', str(port), capture_output=True, text=True).stdout.strip()
                return 'http://' + address

            api, git = endpoint(4000) + '/admin/graphql', endpoint(9000)
            token = None

            def graphql(query, variables):
                headers = {'Content-Type': 'application/json'}
                if token:
                    headers['Authorization'] = 'Bearer ' + token
                request = urllib.request.Request(api, json.dumps({'query': query, 'variables': variables}).encode(), headers)
                with urllib.request.urlopen(request, timeout=15) as response:
                    reply = json.load(response)
                if reply.get('errors'):
                    raise RuntimeError('GraphQL bootstrap: ' + redact(json.dumps(reply['errors'])))
                return reply['data']

            token = graphql('mutation($username:String!,$password:String!){login(input:{username:$username,password:$password}){token{accessToken}}}',
                            {'username': 'admin', 'password': password})['login']['token']['accessToken']
            sensitive.append(token)
            protected(state / 'token', token)
            namespace = 'gs-m1-ci'
            graphql('mutation($input:CreateNamespaceInput!){createNamespace(input:$input){namespace{id}}}',
                    {'input': {'apiVersion': 'gitstore.dev/v1beta1', 'kind': 'Namespace',
                               'metadata': {'name': namespace}, 'spec': {'title': 'CLI CI', 'tier': 'ORGANIZATION'}}})
            if args.seed_v2:
                wait_for_namespace_ready(graphql, namespace)
            # These exact readiness errors occur before mutation admission; all
            # other errors fail immediately rather than risking duplicate submissions.
            deadline = time.monotonic() + 120
            while True:
                try:
                    graphql('mutation($input:CreateRepositoryInput!){createRepository(input:$input){repository{id}}}',
                            {'input': {'apiVersion': 'gitstore.dev/v1beta1', 'kind': 'Repository',
                                       'metadata': {'namespace': namespace, 'name': 'catalog'},
                                       'spec': {'defaultBranch': 'main', 'visibility': 'PRIVATE', 'storageClass': 'standard'}}})
                    break
                except RuntimeError as error:
                    message = str(error)
                    if (
                        'namespace system repository is unavailable' not in message
                        and 'tier unavailable: namespace origin not installed' not in message
                    ) or time.monotonic() > deadline:
                        raise
                    time.sleep(1)
            deadline = time.monotonic() + 120
            while True:
                request = urllib.request.Request(git + '/gs-m1-ci/catalog.git/info/refs?service=git-upload-pack',
                                                 headers={'Authorization': 'Bearer ' + token})
                try:
                    with urllib.request.urlopen(request, timeout=10) as response:
                        if response.status == 200:
                            break
                except urllib.error.HTTPError as error:
                    if error.code not in (404, 409, 503):
                        raise
                if time.monotonic() > deadline:
                    raise RuntimeError('Repository storage did not become available')
                time.sleep(1)
            protected(state / 'git-credential.json', json.dumps({'username': 'admin', 'password': password}))
            cli_api = api
            if pinned:
                import importlib.util
                proxy_spec = importlib.util.spec_from_file_location('prefix_proxy', FIXTURE / 'prefix_proxy.py')
                proxy_module = importlib.util.module_from_spec(proxy_spec)
                proxy_spec.loader.exec_module(proxy_module)
                proxy = proxy_module.Proxy(api)
                proxy.start()
                cli_api = proxy.endpoint
                probe = urllib.request.Request(cli_api, json.dumps({'query':'{namespaces(first:1){pageInfo{hasNextPage}}}'}).encode(),
                    {'Content-Type':'application/json', 'Authorization':'Bearer ' + token})
                with urllib.request.urlopen(probe, timeout=15) as response:
                    if json.load(response).get('errors'):
                        raise RuntimeError('owned prefix proxy preflight failed')
            contract_profile = (
                "gitstore-alpha9-2026-11-05" if pinned else
                "gitstore-alpha12-2026-11-26"
            )
            protected(state / 'cli.toml', f'''version = 1
current_context = "integration"
[contexts.integration]
endpoint = "{cli_api}"
allow_loopback_http = true
contract_profile = "{contract_profile}"
account = "admin"
namespace = "gs-m1-ci"
git_endpoint = "{git}"
[contexts.integration.accounts.admin]
issuer = "gitstore"
[contexts.integration.git_auth]
mechanism = "basic"
account = "admin"
issuer = "gitstore"
credential_file = {json.dumps(str(state / 'git-credential.json'))}
''')
            env.update(GITSTORE_IMAGE_CONFIG=str(state / 'cli.toml'),
                       GITSTORE_IMAGE_CREDENTIAL=str(state / 'token'),
                       GITSTORE_IMAGE_PASSWORD=str(state / 'admin-password'),
                       GITSTORE_IMAGE_GIT_URL=git + '/gs-m1-ci/catalog.git')
            # Complete both suites even if one fails; each reports named cases.
            failures = []
            suites = [
                ('Git scenarios', ['cargo', 'test', '--locked', '-p', 'gs', '--test', 'images', '--',
                                   '--ignored', '--nocapture', '--test-threads=1']),
                ('CLI commands', [sys.executable, 'scripts/test_image_commands.py']),
            ]
            if pinned:
                suites.append(('Alpha.9 capabilities', [sys.executable, 'scripts/test_alpha9_commands.py']))
            if args.seed:
                suites.append(('Seed and resume', ['cargo', 'test', '--locked', '-p', 'gs', '--test', 'seed_images', '--',
                                                  '--ignored', '--nocapture', '--test-threads=1']))
            if args.seed_v2_categories:
                suites = [
                    ('V2 CategoryTaxonomy seed and resume',
                     [sys.executable, 'scripts/test_seed_v2_integration.py', '--categories-only'])
                ]
            elif args.seed_v2:
                suites.append(('V2 seed and resume', [sys.executable, 'scripts/test_seed_v2_integration.py']))
            for name, command in suites:
                print(f'Running {name}', flush=True)
                try:
                    timeout = 900 if name in (
                        'V2 seed and resume', 'V2 CategoryTaxonomy seed and resume'
                    ) else 300
                    run(command, timeout=timeout)
                except subprocess.CalledProcessError:
                    failures.append(name)
            if failures:
                raise RuntimeError('Failed suites: ' + ', '.join(failures))
            if pinned:
                scope = 'pinned shipped alpha.9 images'
            elif args.seed_v2_categories:
                scope = 'v2 CategoryTaxonomy seed/resume against published GitStore :latest images'
            elif args.seed_v2:
                scope = 'v2 CategoryTaxonomy/RBAC seed/resume against the selected current-source API'
            else:
                scope = 'published GitStore :latest images'
            print('PASS: ' + scope + '.', flush=True)
        except BaseException:
            failed = True
            # Capture before printing so fixture credentials can be redacted.
            for args in [('ps', '--all'), ('logs', '--no-color', '--tail', '100')]:
                try:
                    print(redact(dc(*args, capture_output=True, text=True).stdout), file=sys.stderr)
                except subprocess.SubprocessError:
                    print('Could not collect Compose diagnostics', file=sys.stderr)
            raise
        finally:
            if proxy:
                print('Owned prefix proxy HTTP requests:', proxy.server.request_count, flush=True)
                proxy.close()
            try:
                dc('down', '--volumes', '--remove-orphans', '--timeout', '10')
            except subprocess.SubprocessError:
                if not failed:
                    raise
                print('Compose cleanup failed; inspect the project named above.', file=sys.stderr)


if __name__ == '__main__':
    main()
