export RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo PATH=/opt/cargo/bin:/usr/local/sbin:/usr/local/bin:/usr/bin:/usr/sbin
export CLAUDE_CREDS= HOME=${HOME:-/root} LANG=C.UTF-8
export CARGO_TARGET_DIR=/tmp/target$(id -u | sed 's/^0$//')
export XDG_RUNTIME_DIR=/run XDG_SESSION_TYPE=wayland WAYLAND_DISPLAY=wayland-0 DISPLAY=:0
export QT_QPA_PLATFORM="wayland;xcb" SDL_VIDEODRIVER=wayland,x11
