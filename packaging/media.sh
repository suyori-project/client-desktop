#!/usr/bin/env bash
# Build libmpv and its media dependencies from verified source for one target.
set -euo pipefail
scripts=$(realpath "$(dirname "$0")")
platform=${1:?expected linux or windows}
archives=$(realpath "${2:?expected verified archives}")
work=$(realpath -m "${3:?expected a clean work directory}")
prefix="$work/install"
jobs=${JOBS:-4}
export SOURCE_DATE_EPOCH=${SOURCE_DATE_EPOCH:?set the source timestamp}
export LC_ALL=C TZ=UTC
mkdir "$work"
cd "$work"

while read -r digest name _; do
    printf '%s  %s\n' "$digest" "$archives/$name" | sha256sum --check
    [[ $name == *.tar.* ]] || continue
    folder=${name%%.*}
    mkdir "$folder"
    tar -xf "$archives/$name" --no-same-owner --strip-components 1 -C "$folder"
done < "$scripts/sources.lock"
cp -r fast_float/include libplacebo/3rdparty/fast_float/
cp -r Vulkan-Headers/include libplacebo/3rdparty/Vulkan-Headers/

export PKG_CONFIG_PATH="$prefix/lib/pkgconfig"
export CFLAGS="-O2 -fPIC -I$work/Vulkan-Headers/include -ffile-prefix-map=$work=/build"
export CXXFLAGS="$CFLAGS"
cross=() cmake_args=() ff_target=() mpv_target=()
case "$platform" in
    linux)
        font_provider=-Dfontconfig=enabled
        ff_target=(--enable-gnutls)
        mpv_target=(-Dalsa=enabled)
        ;;
    windows)
        font_provider=-Ddirectwrite=enabled
        export PKG_CONFIG_LIBDIR="$PKG_CONFIG_PATH"
        cross=(--cross-file "$scripts/mingw.ini")
        cmake_args=(
            -DCMAKE_SYSTEM_NAME=Windows
            -DCMAKE_C_COMPILER=x86_64-w64-mingw32-gcc-posix
            -DCMAKE_CXX_COMPILER=x86_64-w64-mingw32-g++-posix
        )
        ff_target=(--enable-cross-compile --arch=x86_64 --target-os=mingw32
            --cross-prefix=x86_64-w64-mingw32- --enable-schannel)
        mpv_target=(-Dwasapi=enabled -Dwin32-threads=enabled
            -Dshaderc=enabled -Dspirv-cross=enabled -Dd3d11=enabled
            '-Dc_link_args=-static -static-libgcc -Wl,--no-insert-timestamp')
        ;;
    *) echo 'Expected linux or windows' >&2; exit 1 ;;
esac

# No fallback subprojects or automatic features. Keep the dependencies and
# license notices identical regardless of which other libraries are installed.
common=(--prefix="$prefix" --libdir=lib --buildtype=release --wrap-mode=nodownload
    -Dauto_features=disabled "${cross[@]}")
build_library() {
    local target=$1
    shift
    meson setup "build-$target" "$target" "${common[@]}" --default-library=static "$@"
    ninja -C "build-$target" -j "$jobs" install
}

cmake -G Ninja -B build-zlib -S zlib -DCMAKE_INSTALL_PREFIX="$prefix" \
    -DCMAKE_INSTALL_LIBDIR=lib -DCMAKE_BUILD_TYPE=Release -DZLIB_BUILD_SHARED=OFF \
    -DZLIB_BUILD_TESTING=OFF "${cmake_args[@]}"
ninja -C build-zlib -j "$jobs" install
# zlib 1.4 installs MinGW static archives with an s suffix but advertises -lz.
if [[ $platform == windows ]]; then
    ln -s libzs.a "$prefix/lib/libz.a"
fi
build_library dav1d -Denable_tools=false -Denable_tests=false
build_library freetype -Dzlib=system
build_library fribidi -Ddocs=false -Dtests=false -Dbin=false
build_library harfbuzz -Dtests=disabled -Dutilities=disabled -Dsubset=disabled \
    -Draster=disabled -Dvector=disabled -Dgpu=disabled
build_library libass -Dasm=enabled "$font_provider"
build_library libplacebo -Ddemos=false

mkdir build-ffmpeg
(
    cd build-ffmpeg
    ../ffmpeg/configure --prefix="$prefix" --extra-cflags="-I$prefix/include" \
        --extra-ldflags="-L$prefix/lib" --pkg-config=pkg-config \
        --enable-static --disable-shared --enable-pic --disable-debug --disable-doc \
        --disable-programs --disable-devices --disable-encoders --disable-muxers \
        --disable-autodetect --disable-gpl --disable-version3 --disable-nonfree \
        --enable-libdav1d --enable-zlib "${ff_target[@]}"
    make -j "$jobs" install
)

# libplacebo, shaderc, and SPIRV-Cross use C++ functions; link libstdc++ explicitly.
cxx=-lstdc++
if [[ $platform == windows ]]; then
    cxx=$(x86_64-w64-mingw32-g++-posix -print-file-name=libstdc++.a)
    test -f "$cxx"

    # Build static shaderc + SPIRV-Cross for native Windows D3D11 zero-copy rendering in libmpv.
    ln -s "$work/glslang" shaderc/third_party/glslang
    ln -s "$work/SPIRV-Tools" shaderc/third_party/spirv-tools
    ln -s "$work/SPIRV-Headers" shaderc/third_party/spirv-headers
    cmake -G Ninja -B build-shaderc -S shaderc -DCMAKE_INSTALL_PREFIX="$prefix" \
        -DCMAKE_INSTALL_LIBDIR=lib -DCMAKE_BUILD_TYPE=Release \
        -DBUILD_SHARED_LIBS=OFF -DSHADERC_SKIP_TESTS=ON -DSHADERC_SKIP_EXAMPLES=ON \
        -DSHADERC_SKIP_COPYRIGHT_CHECK=ON -DSHADERC_SKIP_PROGRAMS=ON \
        -DSPIRV_SKIP_TESTS=ON -DSPIRV_SKIP_EXECUTABLES=ON \
        -DENABLE_GLSLANG_BINARIES=OFF -DENABLE_CTEST=OFF "${cmake_args[@]}"
    ninja -C build-shaderc -j "$jobs" install
    if [[ -f "$prefix/lib/pkgconfig/shaderc_combined.pc" ]]; then
        cp "$prefix/lib/pkgconfig/shaderc_combined.pc" "$prefix/lib/pkgconfig/shaderc.pc"
    fi
    sed -i "/^Libs:/s|$| $cxx|" "$prefix/lib/pkgconfig/shaderc.pc"

    cmake -G Ninja -B build-spirv-cross -S SPIRV-Cross -DCMAKE_INSTALL_PREFIX="$prefix" \
        -DCMAKE_INSTALL_LIBDIR=lib -DCMAKE_BUILD_TYPE=Release \
        -DSPIRV_CROSS_STATIC=ON -DSPIRV_CROSS_SHARED=OFF -DSPIRV_CROSS_CLI=OFF \
        -DSPIRV_CROSS_ENABLE_TESTS=OFF -DSPIRV_CROSS_ENABLE_C_API=ON \
        -DSPIRV_CROSS_ENABLE_HLSL=ON -DSPIRV_CROSS_ENABLE_GLSL=ON \
        -DSPIRV_CROSS_ENABLE_MSL=OFF -DSPIRV_CROSS_ENABLE_CPP=OFF \
        -DSPIRV_CROSS_ENABLE_REFLECT=OFF -DSPIRV_CROSS_ENABLE_UTIL=OFF "${cmake_args[@]}"
    ninja -C build-spirv-cross -j "$jobs" install
    cat > "$prefix/lib/pkgconfig/spirv-cross-c-shared.pc" <<EOF
prefix=$prefix
exec_prefix=\${prefix}
libdir=\${prefix}/lib
includedir=\${prefix}/include/spirv_cross

Name: spirv-cross-c-shared
Description: Static SPIRV-Cross C API for libmpv D3D11
Version: 0.68.0
Libs: -L\${libdir} -lspirv-cross-c -lspirv-cross-hlsl -lspirv-cross-glsl -lspirv-cross-core $cxx
Cflags: -I\${includedir}
EOF
fi
sed -i "/^Libs:/s|$| $cxx|" "$prefix/lib/pkgconfig/libplacebo.pc"
# Link every local static dependency, while leaving system libraries dynamic.
meson setup build-mpv mpv "${common[@]}" --default-library=shared \
    -Dlibmpv=true -Dcplayer=false -Dbuild-date=false -Dgpl=false -Dgl=enabled -Dplain-gl=enabled \
    -Db_lundef=true "${mpv_target[@]}"
ninja -C build-mpv -j "$jobs" install
