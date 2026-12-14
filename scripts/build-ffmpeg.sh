#!/usr/bin/env bash
set -euo pipefail

if [[ $# != 3 ]]; then
    echo 'Usage: build-ffmpeg.sh <verified-source-dir> <build-dir> <install-dir>' >&2
    exit 2
fi

source_dir=$(cd "$1" && pwd -P)
mkdir -p "$2" "$3"
build_dir=$(cd "$2" && pwd -P)
install_dir=$(cd "$3" && pwd -P)
if [[ "$source_dir" == "$build_dir" || "$build_dir" == "$install_dir" || "$install_dir" == / ]]; then
    echo 'Source, build and install directories must be separate' >&2
    exit 2
fi
if [[ -n ${MELONDAE_MSVC_BIN:-} ]]; then
    export PATH="$(cygpath -u "$MELONDAE_MSVC_BIN"):/mingw64/bin:$PATH"
fi
command -v cl.exe nasm make cmp >/dev/null
cd "$build_dir"
bash "$source_dir/configure" \
    --prefix="$install_dir" --toolchain=msvc --target-os=win32 --arch=x86_64 \
    --enable-shared --disable-static --disable-gpl --disable-nonfree --disable-version3 \
    --disable-autodetect --disable-everything --disable-network --disable-doc \
    --disable-debug --disable-ffplay --disable-avdevice \
    --enable-ffmpeg --enable-ffprobe --enable-protocol=file,pipe \
    --enable-demuxer=mov,matroska,avi --enable-muxer=rawvideo \
    --enable-encoder=rawvideo,wrapped_avframe \
    --enable-decoder=h264,hevc,av1,vp8,vp9,mpeg4,mpeg2video,mjpeg,prores,rawvideo,ffv1,h263,dnxhd \
    --enable-parser=h264,hevc,av1,vp8,vp9,mpeg4video,mpegvideo,mjpeg,h263,dnxhd \
    --enable-filter=scale,format,setsar,transpose,hflip,vflip,trim,atrim,null,anull
make -r -j"${MELONDAE_FFMPEG_JOBS:-1}"
make -r install
mkdir -p "$install_dir/licenses"
cp "$source_dir/LICENSE.md" "$source_dir/COPYING.LGPLv2.1" "$install_dir/licenses/"
