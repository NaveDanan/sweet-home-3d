"""Download the pinned manifest and verify SHA256 or Hugging Face Git hashes."""
import hashlib
import json
from pathlib import Path
import subprocess
import sys


def verify(path, item):
    if not path.is_file() or path.stat().st_size != item['size']:
        return False
    digest = hashlib.sha256() if item['hash_kind'] == 'sha256' else hashlib.sha1()
    if item['hash_kind'] == 'git-blob-sha1':
        digest.update(f"blob {item['size']}\0".encode())
    with path.open('rb') as stream:
        while chunk := stream.read(4*1024*1024): digest.update(chunk)
    return digest.hexdigest() == item['hash']


def main():
    destination = Path(sys.argv[1]).resolve()
    manifest = json.loads(Path(sys.argv[2]).read_text(encoding='utf-8-sig'))
    for item in manifest:
        path = destination/item['name']
        path.parent.mkdir(parents=True, exist_ok=True)
        if not verify(path, item):
            partial = path.with_name(path.name+'.partial')
            print(f"Downloading {item['name']}", flush=True)
            subprocess.run(['curl.exe','--fail','--location','--retry','6','--continue-at','-',
                '--output',str(partial),item['url']],check=True)
            if not verify(partial, item): raise RuntimeError(f"Checksum mismatch: {partial}")
            partial.replace(path)
        print(f"Verified {item['name']}", flush=True)


if __name__ == '__main__': main()
