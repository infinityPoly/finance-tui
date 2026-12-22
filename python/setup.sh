#!/usr/bin/env bash
# Sets up Python for the SEC reports, all inside python/.env. Your own Python
# is only used to fetch the tools. Cargo runs this when needed (see build.rs).
# Safe to run again; delete python/.env to undo.
set -euo pipefail
cd "$(dirname "$0")"
env="$PWD/.env"
export UV_PYTHON_INSTALL_DIR="$env/pythons" UV_PYTHON_BIN_DIR="$env/bin" UV_CACHE_DIR="$env/uv-cache"

python3 -m venv "$env/tools"
"$env/tools/bin/python" -m pip install --quiet --disable-pip-version-check uv
uv="$env/tools/bin/uv"
"$uv" venv --quiet --allow-existing --python 3.12 "$env/venv"
"$uv" pip install --quiet --python "$env/venv/bin/python" -r requirements.txt
rm -rf "$UV_CACHE_DIR" # only useful for installing again
version="$("$env/venv/bin/python" -c 'import edgar; print("EdgarTools", edgar.__version__)')"
cp requirements.txt "$env/installed.txt" # tells build.rs that all is done
echo "Ready: $version"
