#!/bin/bash
# A small FFmpeg for Windows: reads everything FFmpeg itself reads, writes only what VH Suite writes. Run on Ubuntu.
# (BtbN's build brings some eighty libraries more; what is left out here is encoders and libraries nobody calls.)
set -euo pipefail
W=${1:-/tmp/ffb}; P=$W/p; H=x86_64-w64-mingw32; HERE=$(cd "$(dirname "$0")" && pwd)
sudo apt-get update -qq; sudo apt-get install -y -qq gcc-mingw-w64-x86-64-posix g++-mingw-w64-x86-64-posix nasm meson ninja-build cmake pkg-config libz-mingw-w64-dev zip >/dev/null
mkdir -p "$P"; cd "$W"
export CC=$H-gcc-posix CXX=$H-g++-posix PKG_CONFIG_LIBDIR=$P/lib/pkgconfig
get() { git -c advice.detachedHead=false clone -q --depth 1 -b "$2" "$1" "$3"; }
cat > cross.txt <<X
[binaries]
c='$CC'
cpp='$CXX'
ar='$H-ar'
strip='$H-strip'
windres='$H-windres'
[host_machine]
system='windows'
cpu_family='x86_64'
cpu='x86_64'
endian='little'
X
CM="-G Ninja -DCMAKE_SYSTEM_NAME=Windows -DCMAKE_SYSTEM_PROCESSOR=x86_64 -DCMAKE_C_COMPILER=$CC -DCMAKE_CXX_COMPILER=$CXX -DCMAKE_RC_COMPILER=$H-windres -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX=$P -DCMAKE_INSTALL_LIBDIR=lib -DBUILD_SHARED_LIBS=OFF"
get https://github.com/mirror/x264 stable x264
(cd x264; ./configure --host=$H --cross-prefix=$H- --prefix="$P" --enable-static --disable-cli --disable-opencl --bit-depth=8 >/dev/null; make -j"$(nproc)" -s; make -s install)
get https://github.com/videolan/dav1d 1.5.1 dav1d
(cd dav1d; meson setup b --cross-file ../cross.txt --prefix="$P" --libdir=lib --default-library=static --buildtype=release -Denable_tools=false -Denable_tests=false >/dev/null; ninja -C b install >/dev/null)
# writes the light pictures (AVIF, launcher/src/pictures.rs); reading AV1 is dav1d's part
get https://aomedia.googlesource.com/aom v3.12.1 aom
cmake -S aom -B aom/b $CM -DCONFIG_AV1_DECODER=0 -DENABLE_{DOCS,TESTS,TESTDATA,TOOLS,EXAMPLES}=OFF >/dev/null; cmake --build aom/b --target install >/dev/null
get https://github.com/xiph/opus v1.5.2 opus
cmake -S opus -B opus/b $CM -DOPUS_BUILD_PROGRAMS=OFF -DOPUS_BUILD_TESTING=OFF -DOPUS_STACK_PROTECTOR=OFF -DOPUS_FORTIFY_SOURCE=OFF >/dev/null; cmake --build opus/b --target install >/dev/null
get https://github.com/webmproject/libwebp v1.5.0 webp
cmake -S webp -B webp/b $CM -DWEBP_BUILD_{ANIM_UTILS,CWEBP,DWEBP,GIF2WEBP,IMG2WEBP,VWEBP,WEBPINFO,WEBPMUX,EXTRAS}=OFF >/dev/null; cmake --build webp/b --target install >/dev/null
# an older interface to Nvidia's encoder: works from driver 530 on, not only from the newest
get https://github.com/FFmpeg/nv-codec-headers n12.1.14.0 nv; make -s -C nv PREFIX="$P" install
get https://github.com/intel/libvpl v2.14.0 vpl
cmake -S vpl -B vpl/b $CM -DBUILD_TOOLS=OFF -DBUILD_EXAMPLES=OFF -DBUILD_TESTS=OFF -DINSTALL_EXAMPLES=OFF >/dev/null; cmake --build vpl/b --target install >/dev/null
git clone -q --depth 1 --filter=blob:none --sparse -b v1.4.36 https://github.com/GPUOpen-LibrariesAndSDKs/AMF amf; (cd amf; git sparse-checkout set amf/public/include; mkdir -p "$P/include/AMF"; cp -r amf/public/include/* "$P/include/AMF/")
get https://github.com/FFmpeg/FFmpeg n8.0.1 ffmpeg; cd ffmpeg
ENC=aac,ac3,libaom_av1,libopus,libx264,libwebp,libwebp_anim,png,mjpeg,mpeg4,gif,flac,pcm_s16le,pcm_f32le,rawvideo,wrapped_avframe,webvtt,subrip,srt,ass,mov_text,h264_nvenc,h264_qsv,h264_amf
./configure --prefix="$W/out" --arch=x86_64 --target-os=mingw32 --cross-prefix=$H- --cc=$CC --cxx=$CXX --pkg-config=pkg-config --pkg-config-flags=--static \
  --extra-cflags="-I$P/include" --extra-ldflags="-L$P/lib -static" --extra-libs="-lstdc++" --enable-gpl --enable-version3 --enable-shared --disable-static --disable-doc --disable-debug --disable-ffplay \
  --disable-autodetect --enable-zlib --enable-schannel --enable-mediafoundation --enable-d3d11va --enable-dxva2 --enable-w32threads --disable-indevs --enable-indev=lavfi --disable-outdevs \
  --enable-libx264 --enable-libdav1d --enable-libaom --enable-libopus --enable-libwebp --enable-ffnvcodec --enable-nvenc --enable-nvdec --enable-cuvid --enable-libvpl --enable-amf --disable-decoder=libaom_av1 --disable-encoders --enable-encoder=$ENC || { tail -40 ffbuild/config.log; exit 1; }
make -j"$(nproc)" -s 2>&1 | grep -E "error|Error" || true; make -s install
cd "$W/out/bin"; rm -f *.lib; $H-strip *.exe *.dll; ls -l; cp ../../ffmpeg/COPYING.GPLv3 LICENSE-ffmpeg.txt
rm -f "$HERE/ffmpeg-win64.zip"; zip -q -9 "$HERE/ffmpeg-win64.zip" *; ls -l "$HERE/ffmpeg-win64.zip"
