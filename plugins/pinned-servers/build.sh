#!/usr/bin/env bash
# QuickJS (API 2) plugin: nothing to compile. Syntax + manifest check.
set -euo pipefail
cd "$(dirname "$0")"
node --check plugin.js
python3 -c "import json; d=json.load(open('yapfast-plugin.json')); assert d['api']==2; print('manifest OK:', d['version'])"
