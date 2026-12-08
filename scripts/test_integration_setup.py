#!/usr/bin/env python3
"""Regression tests for the published-image Compose readiness setup."""
import json
from pathlib import Path
import sys
from types import SimpleNamespace
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parent))
import integration_readiness
import test_integration


class LatestGitServiceProbeTests(unittest.TestCase):
    def setUp(self):
        self.services = {
            "git-service": {"healthcheck": {"disable": True}},
            "git-service-probe": {
                "image": "alpine:3.23.3",
                "healthcheck": {
                    "test": ["CMD", "nc", "-z", "-w", "1", "git-service", "50051"]
                },
            },
            "api": {
                "depends_on": {
                    "git-service": {"condition": "service_started"},
                    "git-service-probe": {"condition": "service_healthy"},
                }
            },
        }

    def validate(self):
        result = SimpleNamespace(stdout=json.dumps({"services": self.services}))
        with patch.object(test_integration.subprocess, "run", return_value=result):
            test_integration.validate_latest_git_service_probe(["docker", "compose"], {})

    def test_accepts_shell_free_sidecar_probe(self):
        self.validate()

    def test_rejects_in_image_git_service_healthcheck(self):
        self.services["git-service"]["healthcheck"] = {
            "test": ["CMD-SHELL", "/bin/sh -c 'nc -z git-service 50051'"]
        }
        with self.assertRaisesRegex(RuntimeError, "must not run an in-image shell healthcheck"):
            self.validate()

    def test_rejects_shell_based_sidecar_probe(self):
        self.services["git-service-probe"]["healthcheck"]["test"] = [
            "CMD-SHELL", "nc -z git-service 50051"
        ]
        with self.assertRaisesRegex(RuntimeError, "verified shell-free Alpine TCP probe"):
            self.validate()

    def test_api_waits_for_sidecar_health(self):
        self.services["api"]["depends_on"]["git-service-probe"]["condition"] = "service_started"
        with self.assertRaisesRegex(RuntimeError, "must wait for the external git-service TCP probe"):
            self.validate()


class NamespaceReadinessTests(unittest.TestCase):
    def test_waits_for_ready_status_and_exact_authorization_readiness(self):
        responses = iter([
            {"namespace": {"status": {"conditions": [
                {"type": "Ready", "status": "TRUE"},
                {"type": "SystemRepoReady", "status": "FALSE"},
            ]}}},
            {"namespace": {"status": {"conditions": [
                {"type": "Ready", "status": "TRUE"},
                {"type": "SystemRepoReady", "status": "TRUE"},
            ]}}},
            {"repository": {"id": "repo-id"}},
            RuntimeError("AUTHORIZATION_UNAVAILABLE"),
            {"namespace": {"status": {"conditions": [
                {"type": "Ready", "status": "TRUE"},
                {"type": "SystemRepoReady", "status": "TRUE"},
            ]}}},
            {"repository": {"id": "repo-id"}},
            {"accessReview": {"status": {"allowed": True, "hypothetical": False}}},
        ])
        calls = []

        def graphql(query, variables):
            calls.append((query, variables))
            response = next(responses)
            if isinstance(response, Exception):
                raise response
            return response

        with patch.object(integration_readiness.time, "sleep") as sleep:
            integration_readiness.wait_for_namespace_ready(graphql, "test-ns", timeout=10)
        self.assertEqual(len(calls), 7)
        self.assertEqual(calls[0][1], {"by": {"name": "test-ns"}})
        self.assertEqual(calls[3][0], integration_readiness.SYSTEM_REPOSITORY_ACCESS_REVIEW_QUERY)
        self.assertEqual(sleep.call_count, 2)

    def test_does_not_retry_other_authorization_failures(self):
        responses = iter([
            {"namespace": {"status": {"conditions": [
                {"type": "Ready", "status": "TRUE"},
                {"type": "SystemRepoReady", "status": "TRUE"},
            ]}}},
            {"repository": {"id": "repo-id"}},
            RuntimeError("FORBIDDEN"),
        ])

        def graphql(_query, _variables):
            response = next(responses)
            if isinstance(response, Exception):
                raise response
            return response

        with patch.object(integration_readiness.time, "sleep") as sleep:
            with self.assertRaisesRegex(RuntimeError, "FORBIDDEN"):
                integration_readiness.wait_for_namespace_ready(graphql, "test-ns")
        sleep.assert_not_called()

    def test_reports_bounded_timeout_and_last_conditions(self):
        condition = {"type": "SystemRepoReady", "status": "FALSE"}
        with patch.object(integration_readiness.time, "monotonic", side_effect=[0, 0, 2]):
            with patch.object(integration_readiness.time, "sleep"):
                with self.assertRaisesRegex(RuntimeError, "conditions=.*SystemRepoReady"):
                    integration_readiness.wait_for_namespace_ready(
                        lambda _query, _variables: {
                            "namespace": {"status": {"conditions": [condition]}}
                        },
                        "test-ns",
                        timeout=1,
                    )


class IntegrationStartupTests(unittest.TestCase):
    def test_starts_dependencies_and_polls_only_healthchecked_entrypoints(self):
        calls = []
        inspections = []

        def dc(*args, **_kwargs):
            calls.append(args)
            return SimpleNamespace(stdout="container-id")

        def run(args, **_kwargs):
            inspections.append(args)
            return SimpleNamespace(stdout="running|healthy")

        test_integration.start_integration_services(
            dc,
            run,
        )
        self.assertEqual(
            [
                ("up", "--detach", "api", "controller-manager"),
                ("ps", "--quiet", "api"),
                ("ps", "--quiet", "controller-manager"),
            ],
            calls,
        )
        self.assertEqual(len(inspections), 2)

    def test_health_wait_has_a_bounded_timeout(self):
        dc = lambda *_args, **_kwargs: SimpleNamespace(stdout="container-id")
        run = lambda *_args, **_kwargs: SimpleNamespace(stdout="running|starting")
        with patch.object(test_integration.time, "monotonic", side_effect=[0, 0, 2]):
            with patch.object(test_integration.time, "sleep"):
                with self.assertRaisesRegex(RuntimeError, "did not become healthy"):
                    test_integration.start_integration_services(dc, run, timeout=1)

    def test_fails_fast_with_unhealthy_or_exited_diagnostics(self):
        dc = lambda *_args, **_kwargs: SimpleNamespace(stdout="container-id")
        for state, message in (
            ("running|unhealthy", "became unhealthy"),
            ("exited|none", "exited before becoming healthy"),
        ):
            with self.subTest(state=state):
                run = lambda *_args, state=state, **_kwargs: SimpleNamespace(stdout=state)
                with self.assertRaisesRegex(RuntimeError, message):
                    test_integration.start_integration_services(dc, run)


if __name__ == "__main__":
    unittest.main()
