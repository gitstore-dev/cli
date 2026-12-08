"""Individually reported gs command checks for the disposable image installation."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time
import unittest
import uuid

ROOT = Path(__file__).resolve().parent.parent


class Commands(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix='gs-command-')
        self.addCleanup(self.temp.cleanup)
        self.directory = Path(self.temp.name)
        self.config = self.directory / 'config.toml'
        self.config.write_text(Path(os.environ['GITSTORE_IMAGE_CONFIG']).read_text())
        self.credential = Path(os.environ['GITSTORE_IMAGE_CREDENTIAL'])
        self.env = {'HOME': self.temp.name, 'PATH': '/nonexistent'}

    def invoke(self, args, code=0, credential=None, raw=False):
        command = [str(ROOT / 'target/debug/gs'), '--config', str(self.config),
                   '--credential-file', str(credential or self.credential), '--non-interactive']
        if not raw:
            command.extend(['-o', 'json'])
        result = subprocess.run([*command, *args], env=self.env, cwd=self.directory,
                                capture_output=True, text=True, timeout=30)
        if not raw:
            secret = self.credential.read_text().strip()
            self.assertTrue(secret not in result.stdout + result.stderr, 'Credential leaked in CLI output')
        self.assertEqual(
            result.returncode, code,
            f'{args[0]}: {result.stderr}; stdout={result.stdout[-4000:]}',
        )
        if raw:
            return result.stdout
        if not result.stdout:
            return None
        value = json.loads(result.stdout)
        if code == 0 and args[:2] != ['api', 'graphql']:
            self.assertEqual(value['apiVersion'], 'cli.gitstore.dev/v2')
            self.assertIsInstance(value['kind'], str)
            value = value['data']
            if args[0] == 'read':
                value = value['resource']
        return value

    def graphql(self, query, variables=None):
        envelope = self.directory / 'graphql.json'
        envelope.write_text(json.dumps({'query': query, 'variables': variables or {}}))
        response = self.invoke(['api', 'graphql', '--input', str(envelope)])
        self.assertNotIn('errors', response)
        return response['data']

    def wait_resource_ready(self, kind, identity):
        self.assertIn(kind, ('namespace', 'repository', 'product', 'category'))
        # Wait for initial controller status writes before fixture cleanup.
        # Let this fixture finish reconciliation before the single optimistic
        # delete; the CLI must still surface conflicts rather than retry writes.
        deadline = time.monotonic() + 15
        while True:
            current = self.graphql('query($id:ID!){'+kind+'(by:{id:$id}){metadata{generation}'
                'status{observedGeneration conditions{type status observedGeneration}}}}', {'id': identity})[kind]
            generation = current['metadata']['generation']
            status = current['status'] or {}
            if status.get('observedGeneration') == generation and any(
                    condition['type'] == 'Ready' and condition['status'] == 'TRUE'
                    # Alpha.9 Category conditions omit observedGeneration;
                    # its enclosing status carries the reconciled generation.
                    and (kind == 'category' or condition['observedGeneration'] == generation)
                    for condition in status.get('conditions', [])):
                break
            self.assertLess(time.monotonic(), deadline, f'Disposable {kind} did not finish initial reconciliation')
            time.sleep(.1)


class LocalCommands(Commands):
    def test_context_list(self):
        contexts = self.invoke(['context', 'list'])
        self.assertTrue(any(item['name'] == 'integration' and item['selected'] for item in contexts))

    def test_context_show(self):
        context = self.invoke(['context', 'show'])
        self.assertEqual(context['namespace'], 'gs-m1-ci')
        self.assertEqual(context['account'], 'admin')

    def test_context_use(self):
        self.invoke(['context', 'use', 'integration'])
        self.assertEqual(self.invoke(['context', 'show'])['context'], 'integration')

    def test_config_validate(self):
        self.assertTrue(self.invoke(['config', 'validate'])['valid'])

    def test_auth_status_with_protected_file(self):
        status = self.invoke(['auth', 'status'])
        self.assertTrue(status['present'])
        self.assertFalse(status['verified'])

    def test_auth_token_explicit_raw_output(self):
        output = self.invoke(['auth', 'token'], raw=True)
        self.assertTrue(output.strip() == self.credential.read_text().strip(), 'Explicit token output differs')

    def test_auth_switch(self):
        with self.config.open('a') as config:
            config.write('\n[contexts.integration.accounts.secondary]\nissuer = "gitstore"\n')
        self.invoke(['auth', 'switch', 'secondary'])
        self.assertEqual(self.invoke(['context', 'show'])['account'], 'secondary')


class GraphqlCommands(Commands):
    def test_explicit_query_with_typed_variable(self):
        data = self.invoke(['api', 'graphql', '-f',
                            'query=query($name:String!){namespace(by:{name:$name}){metadata{name}}}',
                            '-F', 'name=gs-m1-ci'])['data']
        self.assertEqual(data['namespace']['metadata']['name'], 'gs-m1-ci')

    def test_invalid_credential_is_rejected(self):
        invalid = self.directory / 'invalid-token'
        invalid.touch(mode=0o600)
        invalid.write_text('synthetic-invalid-token')
        self.invoke(['api', 'graphql', '-f', 'query={namespaces(first:1){pageInfo{hasNextPage}}}'],
                    code=3, credential=invalid)


class InspectionCommands(Commands):
    def test_read_namespace(self):
        self.assertEqual(self.invoke(['read', 'namespace', 'gs-m1-ci'])['metadata']['name'], 'gs-m1-ci')

    def test_read_repository(self):
        self.assertEqual(self.invoke(['read', 'repository', 'catalog'])['spec']['defaultBranch'], 'main')

    def test_read_collection_missing_preserves_not_found_error(self):
        # Alpha.9 returns an explicit NOT_FOUND GraphQL error for a missing Collection.
        result = self.invoke(['read', 'collection', 'gs-m1-absent-' + uuid.uuid4().hex[:12]], code=4)
        self.assertTrue(result['errors'])
        self.assertEqual(result['errors'][0]['extensions']['code'], 'NOT_FOUND')

    def test_read_file_missing_is_not_found(self):
        self.invoke(['read', 'file', 'gs-m1-absent-' + uuid.uuid4().hex[:12]], code=4)

    def check_list(self, kind):
        page = self.invoke(['list', kind, '--first', '1'])
        self.assertIsInstance(page['items'], list)
        self.assertLessEqual(len(page['items']), 1)
        self.assertIsInstance(page['pageInfo']['hasNextPage'], bool)

    def test_list_namespace(self):
        self.check_list('namespace')

    def test_list_repository(self):
        self.check_list('repository')

    def test_list_product(self):
        if 'contract_profile = "gitstore-alpha9-2026-11-05"' in self.config.read_text():
            self.skipTest('alpha.9 lane intentionally excludes unsupported current-schema Product operations')
        self.check_list('product')

    def test_list_category(self):
        self.check_list('category')

    def test_list_collection(self):
        self.check_list('collection')


class AuthoringCommands(Commands):
    kind = None
    manifest_kind = None

    def setUp(self):
        super().setUp()
        self.name = 'gs-m1-' + uuid.uuid4().hex[:12]
        self.identity = None
        self.document = self.directory / 'resource.md'
        self.document.write_text('---\n' + json.dumps({
            'apiVersion': 'catalog.gitstore.dev/v1beta1', 'kind': self.manifest_kind,
            'metadata': {'name': self.name, 'namespace': 'gs-m1-ci'},
            'spec': {'title': 'Disposable command acceptance fixture'}}, ensure_ascii=False)
            + '\n---\nCafé\n\n', encoding='utf-8')
        self.addCleanup(self.remove_fixture)

    def create_fixture(self):
        result = self.invoke(['create', '-f', str(self.document)])
        item = result['items'][0]
        self.identity = item['resource']['id']
        self.assertEqual(item['submission'], 'accepted')
        return item['resource']

    def remove_fixture(self):
        if self.identity:
            self.wait_resource_ready(self.kind, self.identity)
            self.invoke(['delete', self.kind, '--id', self.identity])

    def test_create(self):
        resource = self.create_fixture()
        self.assertEqual(resource['kind'], self.manifest_kind)
        self.assertEqual(resource['metadata']['name'], self.name)
        if self.kind != 'product':
            self.assertEqual(resource['body'], 'Café\n\n')

    def test_read_by_name_preserves_body(self):
        self.create_fixture()
        resource = self.invoke(['read', self.kind, self.name])
        self.assertEqual(resource['id'], self.identity)
        self.assertEqual(resource['body'], 'Café\n\n')

    def test_read_by_id(self):
        self.create_fixture()
        self.assertEqual(self.invoke(['read', self.kind, '--id', self.identity])['metadata']['name'], self.name)

    def test_delete_by_id(self):
        self.create_fixture()
        self.wait_resource_ready(self.kind, self.identity)
        result = self.invoke(['delete', self.kind, '--id', self.identity])
        self.assertIn(result['outcome'], ['TERMINATION_STARTED', 'ALREADY_TERMINATING'])
        self.identity = None

    def test_delete_by_name(self):
        self.create_fixture()
        self.wait_resource_ready(self.kind, self.identity)
        result = self.invoke(['delete', self.kind, self.name])
        self.assertIn(result['outcome'], ['TERMINATION_STARTED', 'ALREADY_TERMINATING'])
        self.identity = None


class ProductCommands(AuthoringCommands):
    kind = 'product'
    manifest_kind = 'Product'

    def setUp(self):
        super().setUp()
        if 'contract_profile = "gitstore-alpha9-2026-11-05"' in self.config.read_text():
            self.skipTest('alpha.9 lane intentionally excludes unsupported current-schema Product operations')

    def test_option_schema_round_trip(self):
        options = [{
            'key': 'size',
            'inline': {
                'title': 'Size',
                'dataType': 'CHOICE',
                'values': [
                    {'key': 'm', 'title': 'Medium'},
                    {'key': 'xl', 'title': 'Extra large'},
                ],
            },
        }]
        document = {
            'apiVersion': 'catalog.gitstore.dev/v1beta1',
            'kind': self.manifest_kind,
            'metadata': {'name': self.name, 'namespace': 'gs-m1-ci'},
            'spec': {'title': 'Product option compatibility fixture', 'options': options},
        }
        self.document.write_text(
            '---\n' + json.dumps(document, ensure_ascii=False) + '\n---\nCafé\n\n',
            encoding='utf-8',
        )
        created = self.create_fixture()
        self.assertEqual(created['metadata']['name'], self.name)

        resource = self.invoke(['read', self.kind, '--id', self.identity])
        self.assertEqual(resource['spec']['options'], options)
        cursor = None
        found = False
        for _ in range(10):
            args = ['list', self.kind, '--first', '100']
            if cursor:
                args.extend(['--after', cursor])
            page = self.invoke(args)
            for item in page['items']:
                if item['id'] == self.identity:
                    found = True
                    self.assertEqual(item['spec']['options'], options)
                    break
            if found or not page['pageInfo']['hasNextPage']:
                break
            cursor = page['pageInfo']['endCursor']
        self.assertTrue(found, 'created Product was absent from the paginated list')


class CategoryCommands(AuthoringCommands):
    kind = 'category'
    manifest_kind = 'CategoryTaxonomy'


class LifecycleCommands(Commands):
    def test_delete_namespace_by_id(self):
        name = 'gs-m1-' + uuid.uuid4().hex[:12]
        resource = self.graphql('mutation($input:CreateNamespaceInput!){createNamespace(input:$input){namespace{id}}}',
                                {'input': {'apiVersion': 'gitstore.dev/v1beta1', 'kind': 'Namespace',
                                           'metadata': {'name': name}, 'spec': {'title': 'Disposable', 'tier': 'ORGANIZATION'}}})
        identity = resource['createNamespace']['namespace']['id']
        self.wait_resource_ready('namespace', identity)
        result = self.invoke(['delete', 'namespace', '--id', identity])
        self.assertIn(result['outcome'], ['TERMINATION_STARTED', 'ALREADY_TERMINATING'])

    def test_delete_repository_by_id(self):
        name = 'gs-m1-' + uuid.uuid4().hex[:12]
        resource = self.graphql('mutation($input:CreateRepositoryInput!){createRepository(input:$input){repository{id}}}',
                                {'input': {'apiVersion': 'gitstore.dev/v1beta1', 'kind': 'Repository',
                                           'metadata': {'namespace': 'gs-m1-ci', 'name': name},
                                           'spec': {'defaultBranch': 'main', 'visibility': 'PRIVATE', 'storageClass': 'standard'}}})
        identity = resource['createRepository']['repository']['id']
        self.wait_resource_ready('repository', identity)
        result = self.invoke(['delete', 'repository', '--id', identity])
        self.assertIn(result['outcome'], ['TERMINATION_STARTED', 'ALREADY_TERMINATING'])


def load_tests(loader, tests, pattern):
    return unittest.TestSuite(loader.loadTestsFromTestCase(cls) for cls in (
        LocalCommands, GraphqlCommands, InspectionCommands, ProductCommands, CategoryCommands, LifecycleCommands))


if __name__ == '__main__':
    unittest.main(verbosity=2)
