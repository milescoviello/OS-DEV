export RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo PATH=/opt/cargo/bin:/usr/local/sbin:/usr/local/bin:/usr/bin:/usr/sbin
export CLAUDE_CREDS= HOME=${HOME:-/root} LANG=C.UTF-8
export CARGO_TARGET_DIR=/tmp/target$(id -u | sed 's/^0$//')
