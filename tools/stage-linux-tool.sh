#!/bin/sh
# Copies one of the host's Linux programs, with the shared libraries it needs, into the tree OS-DEV shows them as "/".
# The paths stay the same: ld.so looks for libraries where the program was linked to expect them (RUNPATH).
set -e
ROOT=$1; NAME=$2; BIN=$3
[ -n "$ROOT" ] && [ -n "$NAME" ] || { echo "usage: $0 <lxroot> <name> [binary]" >&2; exit 2; }
[ -n "$BIN" ] || BIN=$(command -v "$NAME" 2>/dev/null || true)
# For a shell builtin `command -v` prints a bare name instead of a path.
case "$BIN" in /*) ;; *) BIN=$(command -v "/usr/bin/$NAME" 2>/dev/null || true) ;; esac
[ -n "$BIN" ] || { echo "  SKIP    $NAME (not installed on the host)"; exit 0; }
BIN=$(readlink -f "$BIN")
[ -f "$BIN" ] || { echo "  SKIP    $NAME ($BIN missing)"; exit 0; }

# RUNPATH and argv[0] refer to the real path.
mkdir -p "$ROOT$(dirname "$BIN")" "$ROOT/usr/bin"
cp -fp "$BIN" "$ROOT$BIN"
[ "$ROOT$BIN" = "$ROOT/usr/bin/$NAME" ] || cp -fp "$BIN" "$ROOT/usr/bin/$NAME"

n=0
for so in $(ldd "$BIN" 2>/dev/null | grep -oE '/[^ ]+\.so[^ ]*'); do
    r=$(readlink -f "$so" 2>/dev/null) || continue
    [ -f "$r" ] || continue
    mkdir -p "$ROOT$(dirname "$so")"
    cp -fp "$r" "$ROOT$so"
    # The host finds these through /etc/ld.so.cache, which the tree does not have.
    mkdir -p "$ROOT/usr/lib64"
    cp -fp "$r" "$ROOT/usr/lib64/$(basename "$so")" 2>/dev/null || true
    n=$((n+1))
done

# Programs open these at run time, so ldd does not list them: Firefox its graphics, glibc its name lookups.
for extra in libEGL.so.1 libGLdispatch.so.0 libglapi.so.0 libgbm.so.1 \
             libwayland-egl.so.1 libdrm.so.2 libGL.so.1; do
    for d in /lib64 /usr/lib64 /lib/x86_64-linux-gnu; do
        [ -f "$d/$extra" ] || continue
        r=$(readlink -f "$d/$extra") || continue
        mkdir -p "$ROOT/usr/lib64" "$ROOT/lib64"
        cp -fp "$r" "$ROOT/usr/lib64/$extra" 2>/dev/null || true
        cp -fp "$r" "$ROOT/lib64/$extra"     2>/dev/null || true
        for so in $(ldd "$r" 2>/dev/null | grep -oE '/[^ ]+\.so[^ ]*'); do
            rr=$(readlink -f "$so" 2>/dev/null) || continue
            [ -f "$rr" ] || continue
            mkdir -p "$ROOT$(dirname "$so")"
            cp -fp "$rr" "$ROOT$so" 2>/dev/null || true
            cp -fp "$rr" "$ROOT/usr/lib64/$(basename "$so")" 2>/dev/null || true
            n=$((n+1))
        done
        n=$((n+1))
        break
    done
done

for extra in libnss_dns.so.2 libnss_files.so.2 libresolv.so.2; do
    for d in /lib64 /usr/lib64 /lib/x86_64-linux-gnu; do
        [ -f "$d/$extra" ] || continue
        r=$(readlink -f "$d/$extra") || continue
        mkdir -p "$ROOT/lib64" "$ROOT/usr/lib64"
        cp -fp "$r" "$ROOT/lib64/$extra"     2>/dev/null || true
        cp -fp "$r" "$ROOT/usr/lib64/$extra" 2>/dev/null || true
        n=$((n+1))
        break
    done
done

# OpenSSL has no certificates of its own. These are its default places.
for ca in /etc/ssl/certs/ca-certificates.crt /etc/pki/tls/certs/ca-bundle.crt \
          /etc/ssl/cert.pem; do
    [ -f "$ca" ] || continue
    mkdir -p "$ROOT/etc/ssl/certs" "$ROOT/etc/pki/tls/certs"
    cp -fp "$ca" "$ROOT/etc/ssl/certs/ca-certificates.crt"
    cp -fp "$ca" "$ROOT/etc/ssl/cert.pem"
    cp -fp "$ca" "$ROOT/etc/pki/tls/certs/ca-bundle.crt"
    break
done

# glibc's default order without this file differs between versions.
mkdir -p "$ROOT/etc"
printf 'hosts:\tfiles dns\npasswd:\tfiles\ngroup:\tfiles\n' > "$ROOT/etc/nsswitch.conf"

# Without /etc/hosts glibc takes the `files` source as broken, not as having no such name.
printf '127.0.0.1\tlocalhost\n::1\t\tlocalhost\n' > "$ROOT/etc/hosts"
printf 'multi on\n' > "$ROOT/etc/host.conf"

# Firefox stops its startup code with an exception when there is no Documents folder.
for d in Desktop Documents Downloads Music Pictures Public Templates Videos; do
    mkdir -p "$ROOT/root/$d"
done
mkdir -p "$ROOT/root/.config"
cat > "$ROOT/root/.config/user-dirs.dirs" <<'XDG'
XDG_DESKTOP_DIR="$HOME/Desktop"
XDG_DOCUMENTS_DIR="$HOME/Documents"
XDG_DOWNLOAD_DIR="$HOME/Downloads"
XDG_MUSIC_DIR="$HOME/Music"
XDG_PICTURES_DIR="$HOME/Pictures"
XDG_PUBLICSHARE_DIR="$HOME/Public"
XDG_TEMPLATES_DIR="$HOME/Templates"
XDG_VIDEOS_DIR="$HOME/Videos"
XDG

echo "  STAGE   $NAME <- $BIN (+ $n shared libs)"
