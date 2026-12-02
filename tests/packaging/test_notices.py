import hashlib
import json
from pathlib import Path
import sys
import tempfile
import tomllib
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / 'runtime/packaging'))
import notices


class NoticeTests(unittest.TestCase):
    def test_oci_client_git_pin_has_complete_source_bound_notices_on_every_platform(self):
        root = Path(__file__).resolve().parents[2]
        package = next(p for p in tomllib.loads((root / 'Cargo.lock').read_text())['package'] if p['name'] == 'oci-client')
        revision = package['source'].rsplit('#', 1)[1]
        self.assertRegex(revision, r'\A[0-9a-f]{40}\Z')
        for platform in ['darwin-arm64', 'darwin-x64', 'linux-arm64', 'linux-x64']:
            inputs = root / 'packaging/release-inputs' / platform
            manifest = json.loads((inputs / 'notices.json').read_text())
            notice, = [c for c in manifest['components'] if c['id'] == 'oci-client@' + package['version']]
            self.assertEqual(notice['cargoSource'], package['source'])
            self.assertEqual(notice['source'], 'https://codeload.github.com/oras-project/rust-oci-client/tar.gz/' + revision)
            material, = [m for m in json.loads((inputs / 'materials.json').read_text()) if m['path'] == notice['sourceArchive']['path']]
            self.assertEqual(material['sha256'], notice['sourceArchive']['sha256'])
            self.assertTrue(notice['licenses'])
            self.assertEqual(notice['licenses'], [{'path': f['path'], 'sha256': f['sha256']} for f in material['files']])

    def test_cli_dependencies_have_source_bound_notices_for_each_release_platform(self):
        root = Path(__file__).resolve().parents[2]
        lock = tomllib.loads((root / 'Cargo.lock').read_text())
        for name, version in [('comfy-table', '7.2.2'), ('unicode-segmentation', '1.13.3'), ('flate2', '1.1.11'), ('miniz_oxide', '0.9.1'), ('adler2', '2.0.1'), ('simd-adler32', '0.3.10'), ('crc32fast', '1.5.6')]:
            package = next(p for p in lock['package'] if p['name'] == name and p['version'] == version)
            identity = f'{name}@{version}'
            archive = f'sources/rust/{name}-{version}.crate'
            for platform in ['darwin-arm64', 'darwin-x64', 'linux-arm64', 'linux-x64']:
                with self.subTest(component=identity, platform=platform):
                    inputs = root / 'packaging/release-inputs' / platform
                    materials = json.loads((inputs / 'materials.json').read_text())
                    manifest = json.loads((inputs / 'notices.json').read_text())
                    material, = [item for item in materials if item['path'] == archive]
                    notice, = [item for item in manifest['components'] if item['id'] == identity]
                    self.assertEqual(material['sha256'], package['checksum'])
                    self.assertEqual(notice['sourceArchive'], {'path': archive, 'sha256': package['checksum']})
                    self.assertEqual(notice['cargoSource'], package['source'])
                    self.assertTrue(material['files'])
                    self.assertEqual(notice['licenses'], [
                        {'path': entry['path'], 'sha256': entry['sha256']}
                        for entry in material['files']
                    ])

    def test_same_package_version_cannot_hide_a_changed_git_commit_or_registry_checksum(self):
        with tempfile.TemporaryDirectory() as temporary:
            root=Path(temporary).resolve()
            (root/'source').write_bytes(b'synthetic full source and notice')
            entry=dict(path='source',sha256=hashlib.sha256((root/'source').read_bytes()).hexdigest())
            source='git+https://github.com/example/library?rev='+('a'*40)+'#'+('a'*40)
            component=dict(id='example@1.0.0',license='MIT',source='https://codeload.github.com/example/library/tar.gz/'+('a'*40),
                licenses=[entry],sourceArchive=entry,cargoSource=source)
            package=dict(name='example',version='1.0.0',source=source)
            notices.generate(root,dict(components=[component]),dict(packages=[package]),[],root/'git-positive')
            package['source']=source.replace('a'*40,'b'*40)
            with self.assertRaises(ValueError):
                notices.generate(root,dict(components=[component]),dict(packages=[package]),[],root/'stale-git')
            component['cargoSource']=package['source']
            with self.assertRaises(ValueError):
                notices.generate(root,dict(components=[component]),dict(packages=[package]),[],root/'stale-archive')
            package.update(source='registry+https://github.com/rust-lang/crates.io-index',sourceChecksum=entry['sha256'])
            component.update(cargoSource=package['source'],source='https://static.crates.io/crates/example/example-1.0.0.crate')
            notices.generate(root,dict(components=[component]),dict(packages=[package]),[],root/'registry-positive')
            package['sourceChecksum']='0'*64
            with self.assertRaises(ValueError):
                notices.generate(root,dict(components=[component]),dict(packages=[package]),[],root/'stale-registry')

    def test_coverage_full_text_and_lgpl_material(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary).resolve()
            (root / 'license').write_text('Synthetic full notice')
            file = {'path': 'license', 'sha256': hashlib.sha256((root / 'license').read_bytes()).hexdigest()}
            item = {'id': 'example@1.0.0', 'license': 'MIT', 'source': 'https://example.org/pinned', 'licenses': [file]}
            manifest = {'components': [item]}
            metadata = {'packages': [{'name': 'example', 'version': '1.0.0', 'source': 'registry'}]}
            notices.generate(root, manifest, metadata, [], root / 'positive')
            self.assertIn('no upgrade compatibility', (root / 'positive/PRERELEASE.txt').read_text())
            with self.assertRaises(ValueError):
                notices.generate(root, {'components': []}, metadata, [], root / 'missing')
            item['license'] = 'LGPL-2.1-or-later'
            with self.assertRaises(KeyError):
                notices.generate(root, manifest, metadata, [], root / 'missing-kit')
            item['correspondingSource'] = {**file, 'releaseAsset': 'source.tar.gz'}
            item['relinkKit'] = {**file, 'releaseAsset': 'relink.tar.gz'}
            notices.generate(root, manifest, metadata, [], root / 'lgpl')
            (root / 'license').write_text('altered')
            with self.assertRaises(ValueError):
                notices.generate(root, manifest, metadata, [], root / 'changed')
