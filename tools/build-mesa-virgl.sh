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
        -Dglvnd=enabled \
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

for dep in libEGL.so.1 libGLESv2.so.2 libGL.so.1 libOpenGL.so.0 libGLX.so.0 libGLdispatch.so.0 \
        libSPIRV-Tools.so libwayland-server.so.0; do
    if [ ! -e "$LXROOT/usr/lib64/$dep" ]; then
        src=$(ls /usr/lib64/$dep 2>/dev/null | head -1)
        [ -n "$src" ] || { echo "build-mesa-virgl: $dep not found on this host" >&2; exit 1; }
        cp -L "$src" "$LXROOT/usr/lib64/$dep"
        echo "    staged dep $dep ($(du -h "$LXROOT/usr/lib64/$dep" | cut -f1))"
    fi
done

echo "==> checking the closure resolves inside the guest root:"
miss=0
for lib in "$LXROOT"/usr/lib64/libEGL_mesa.so.0.0.0 "$LXROOT"/usr/lib64/libgallium-*.so \
           "$LXROOT"/usr/lib64/libEGL.so.1 "$LXROOT"/usr/lib64/libgbm.so.1.0.0; do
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
[ -e "$LXROOT/usr/share/glvnd/egl_vendor.d/50_mesa.json" ] || \
    { echo "build-mesa-virgl: nothing tells libEGL of Mesa" >&2; exit 1; }

echo "==> staged. DRI modules now in the guest:"
ls -la "$LXROOT/usr/lib64/" 2>/dev/null | head -20
