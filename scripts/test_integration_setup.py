#!/usr/bin/env python3
"""Regression tests for the published-image Compose readiness setup."""
import json
from pathlib import Path
import sys
from types import SimpleNamespace
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parent))
import test_integration
import test_seed_v2_integration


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


class SeedV2GitReadinessTests(unittest.TestCase):
    def test_retries_authorization_and_not_found_during_provisioning(self):
        for status in (403, 404, 409, 503):
            with self.subTest(status=status):
                self.assertTrue(test_seed_v2_integration.retry_system_git_probe(status))

    def test_does_not_retry_authentication_or_server_errors(self):
        for status in (401, 500):
            with self.subTest(status=status):
                self.assertFalse(test_seed_v2_integration.retry_system_git_probe(status))


class IntegrationStartupTests(unittest.TestCase):
    def test_waits_for_healthchecked_entrypoints_only(self):
        calls = []
        test_integration.start_integration_services(
            lambda *args: calls.append(args)
        )
        self.assertEqual(
            [("up", "--detach", "--wait", "--wait-timeout", "180", "api", "controller-manager")],
            calls,
        )


if __name__ == "__main__":
    unittest.main()
