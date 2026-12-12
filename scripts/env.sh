# Source from the workspace root. No shell startup files are modified.
if [ -x "$PWD/.local/cargo/bin/cargo" ]; then
  export CARGO_HOME="$PWD/.local/cargo" RUSTUP_HOME="$PWD/.local/rustup"
  export PATH="$CARGO_HOME/bin:$PATH"
fi
mkdir -p "$PWD/.local/tmp"
export TMPDIR="$PWD/.local/tmp" npm_config_cache="$PWD/.local/npm"
export PATH="$PWD/node_modules/.bin:$PATH" CARGO_BUILD_JOBS=4 CARGO_INCREMENTAL=0
