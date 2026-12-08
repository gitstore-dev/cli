"""Read-only readiness checks shared by the disposable integration runners."""
import time


NAMESPACE_READY_QUERY = (
    "query($by:NamespaceBy!){namespace(by:$by){status{"
    "conditions{type status reason message}}}}"
)
SYSTEM_REPOSITORY_QUERY = (
    "query($by:RepositoryBy!){repository(by:$by){id}}"
)
SYSTEM_REPOSITORY_ACCESS_REVIEW_QUERY = (
    "query($review:AccessReviewInput!){accessReview(review:$review){"
    "status{allowed reason hypothetical}}}"
)


def wait_for_namespace_ready(graphql, namespace, timeout=120):
    deadline = time.monotonic() + timeout
    last_conditions = []
    last_issue = None
    while True:
        result = graphql(
            NAMESPACE_READY_QUERY,
            {"by": {"name": namespace}},
        )
        value = result.get("namespace")
        status = value.get("status") if isinstance(value, dict) else None
        conditions = status.get("conditions", []) if isinstance(status, dict) else []
        last_conditions = conditions
        ready = {
            condition.get("type"): condition.get("status")
            for condition in conditions
            if isinstance(condition, dict)
        }
        if ready.get("Ready") == "TRUE" and ready.get("SystemRepoReady") == "TRUE":
            try:
                repository = graphql(
                    SYSTEM_REPOSITORY_QUERY,
                    {
                        "by": {
                            "namespacePath": {
                                "namespace": namespace,
                                "name": "gitstore-system",
                            }
                        }
                    },
                ).get("repository")
                if isinstance(repository, dict) and repository.get("id"):
                    review = graphql(
                        SYSTEM_REPOSITORY_ACCESS_REVIEW_QUERY,
                        {
                            "review": {
                                "apiVersion": "authorization.gitstore.dev/v1beta1",
                                "kind": "SubjectAccessReview",
                                "spec": {
                                    "principal": {"subject": "admin"},
                                    "action": "repository.contents.read",
                                    "resourceRef": {"id": repository["id"]},
                                },
                            }
                        },
                    ).get("accessReview", {}).get("status", {})
                    if review.get("hypothetical"):
                        raise RuntimeError("namespace readiness access review was hypothetical")
                    if review.get("allowed"):
                        return
                    raise RuntimeError(
                        "synthetic admin is not authorized to read the namespace system repository"
                    )
                last_issue = "namespace system repository is not yet visible"
            except RuntimeError as error:
                if not retryable_origin_unavailable(error):
                    raise
                last_issue = str(error)
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            raise RuntimeError(
                f"Namespace {namespace} system repository did not become ready; "
                f"conditions={last_conditions}; issue={last_issue}"
            )
        time.sleep(min(0.5, remaining))


def retryable_origin_unavailable(error):
    message = str(error)
    return (
        "AUTHORIZATION_UNAVAILABLE" in message
        or "tier unavailable: namespace origin not installed" in message
    )
