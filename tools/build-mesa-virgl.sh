#!/bin/bash
set -e
cd "$(dirname "$0")/.."
ROOT=$(pwd)
LXROOT=${LXROOT:-$ROOT/build/lxroot}
GALLIUM=${GALLIUM:-virgl,nouveau}
OUT=${OUT:-/tmp/mesa-$(echo "$GALLIUM" | tr ',' '-')}
SRC=${MESA_SRC:?set MESA_SRC to a Mesa source tarball}
VER=$(basename "$SRC" .tar.xz)

mkdir -p "$OUT"
if [ ! -d "$OUT/$VER" ]; then
    echo "==> extracting $VER"
    tar -xf "$SRC" -C "$OUT"
fi
cd "$OUT/$VER"

if [ ! -f "$OUT/b/build.ninja" ]; then
    rm -rf "$OUT/b"
    echo "==> configuring ($GALLIUM, no LLVM, no GLX, wayland only)"
    meson setup "$OUT/b" \
        --prefix=/usr \
        --libdir=lib64 \
        --buildtype=release \
        -Dgallium-drivers="$GALLIUM" \
        -Dvulkan-drivers= \
        -Dllvm=disabled \
        -Dshared-llvm=disabled \
        -Dplatforms=wayland \
        -Dglx=disabled \
        -Degl=enabled \
        -Dgbm=enabled \
        -Dgles1=disabled \
        -Dgles2=enabled \
        -Dopengl=true \
        -Dglvnd=disabled \
        -Dlegacy-wayland=bind-wayland-display \
        -Dlmsensors=disabled \
        -Dgallium-va=disabled \
        -Dgallium-extra-hud=false \
        -Dvalgrind=disabled \
        -Dlibunwind=disabled \
        -Dtools= 2>&1 | tail -40 || { echo "build-mesa-virgl: meson setup FAILED" >&2; exit 1; }
fi

echo "==> building"
ninja -C "$OUT/b" 2>&1 | tail -5
[ "${PIPESTATUS[0]:-0}" = 0 ] || { echo "build-mesa-virgl: ninja FAILED" >&2; exit 1; }
echo "==> installing to a staging root"
rm -rf "$OUT/stage"
DESTDIR="$OUT/stage" ninja -C "$OUT/b" install 2>&1 | tail -3
[ "${PIPESTATUS[0]:-0}" = 0 ] || { echo "build-mesa-virgl: install FAILED" >&2; exit 1; }
[ -d "$OUT/stage" ] || { echo "build-mesa-virgl: nothing was installed" >&2; exit 1; }

echo
echo "==> what came out (this is the number the LLVM argument is about):"
du -sh "$OUT/stage" 2>/dev/null
find "$OUT/stage" -name "*_dri.so" -o -name "libEGL*" -o -name "libGL*" -o -name "libgbm*" -o -name "libgallium*" \
    | while read -r f; do printf "    %8s  %s\n" "$(du -h "$f" | cut -f1)" "${f#$OUT/stage}"; done

echo "==> staging into $LXROOT"
mkdir -p "$LXROOT"
rm -rf "$OUT/stage/usr/include" "$OUT/stage/usr/lib64/pkgconfig"
( cd "$OUT/stage" && tar cf - . ) | ( cd "$LXROOT" && tar xf - )
# The host's libGL only passes calls on to drivers that register with it. Firefox prefers it and then finds none.
rm -f "$LXROOT"/usr/lib64/libGL.so* "$LXROOT"/usr/lib64/libGLX.so* "$LXROOT"/usr/lib64/libGLdispatch.so* \
    "$LXROOT"/usr/lib64/libOpenGL.so*

for dep in libSPIRV-Tools.so libwayland-server.so.0; do
    if [ ! -e "$LXROOT/usr/lib64/$dep" ]; then
        src=$(ls /usr/lib64/$dep 2>/dev/null | head -1)
        [ -n "$src" ] || { echo "build-mesa-virgl: $dep not found on this host" >&2; exit 1; }
        cp -L "$src" "$LXROOT/usr/lib64/$dep"
        echo "    staged dep $dep ($(du -h "$LXROOT/usr/lib64/$dep" | cut -f1))"
    fi
done

echo "==> checking the closure resolves inside the guest root:"
miss=0
for lib in "$LXROOT"/usr/lib64/libEGL.so.1.0.0 "$LXROOT"/usr/lib64/libgallium-*.so \
           "$LXROOT"/usr/lib64/libGLESv2.so.2.0.0 "$LXROOT"/usr/lib64/libgbm.so.1.0.0; do
    [ -e "$lib" ] || continue
    for n in $(objdump -p "$lib" 2>/dev/null | awk '/NEEDED/{print $2}'); do
        case "$n" in ld-linux*|linux-vdso*) continue ;; esac
        if [ ! -e "$LXROOT/usr/lib64/$n" ] && [ ! -e "$LXROOT/lib64/$n" ] && \
           [ ! -e "$LXROOT/usr/lib/$n" ]; then
            echo "    MISSING  $n (needed by $(basename "$lib"))"; miss=$((miss+1))
        fi
    done
done
[ "$miss" = 0 ] && echo "    all DT_NEEDED entries present" || \
    { echo "build-mesa-virgl: $miss unresolved dependency(ies)" >&2; exit 1; }
for f in libEGL.so.1.0.0 libGLESv2.so.2.0.0; do
    want=$(stat -Lc %s "$OUT/stage/usr/lib64/$f" 2>/dev/null || echo 0)
    got=$(stat -Lc %s "$LXROOT/usr/lib64/$f" 2>/dev/null || echo 0)
    if [ "$want" = 0 ] || [ "$want" != "$got" ]; then
        echo "build-mesa-virgl: $f in the guest root is $got bytes, ours is $want --" >&2
        echo "                  something overwrote it (the host's glvnd stub, most likely)." >&2
        exit 1
    fi
done
echo "==> verified: the guest's libEGL/libGLESv2 are the ones just built"

echo "==> staged. DRI modules now in the guest:"
ls -la "$LXROOT/usr/lib64/" 2>/dev/null | head -20
