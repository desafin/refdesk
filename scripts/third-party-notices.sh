#!/usr/bin/env bash
# Writes THIRD-PARTY-NOTICES.md and THIRD-PARTY-NOTICES-windows.md: what the refdesk executable
# contains besides its own code on Linux and on Windows, with versions and licenses. Rust crates come
# from `cargo tree` (normal dependencies for that platform, without proc-macros and build scripts,
# which do not end up in the executable; Windows with --target x86_64-pc-windows-msvc, so this runs
# on Linux); MuPDF, the libraries it compiles in and the fonts are read from the mupdf-sys,
# freetype-sys, llama-cpp-sys-2 and epaint_default_fonts sources that cargo downloaded.
#
#   scripts/third-party-notices.sh [--check] [--features LIST] [--windows-features LIST]
#
# --check compares instead of writing and fails when a file is out of date.
# --features is passed to cargo for Linux (default: embedded, the build that is released),
# --windows-features for Windows (default: embedded-vulkan, the build that is released).
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"

check=0
features="embedded"
windows_features="embedded-vulkan"
while [ "$#" -gt 0 ]; do
    case "$1" in
        --check) check=1 ;;
        --features)
            if [ "$#" -lt 2 ]; then
                echo "third-party-notices.sh: --features needs a value" >&2
                exit 2
            fi
            features="$2"
            shift
            ;;
        --features=*) features="${1#--features=}" ;;
        --windows-features)
            if [ "$#" -lt 2 ]; then
                echo "third-party-notices.sh: --windows-features needs a value" >&2
                exit 2
            fi
            windows_features="$2"
            shift
            ;;
        --windows-features=*) windows_features="${1#--windows-features=}" ;;
        -h | --help)
            sed -n '2,13p' "$0" | sed 's/^# \{0,1\}//'
            exit 0
            ;;
        *)
            echo "third-party-notices.sh: unknown option: $1" >&2
            exit 2
            ;;
    esac
    shift
done

tmp="$(mktemp)"
trap 'rm -f "$tmp"' EXIT

# Source directory of a downloaded crate, from `cargo metadata` (all platforms).
crate_dir() {
    local manifest
    manifest="$(cargo metadata --format-version 1 --locked "${feature_args[@]}" 2>/dev/null \
        | grep -o "\"manifest_path\":\"[^\"]*/$1-[0-9][^\"/]*/Cargo.toml\"" | head -n 1 \
        | sed 's/^"manifest_path":"//; s/"$//')"
    if [ -z "$manifest" ]; then
        echo "third-party-notices.sh: crate $1 not found in cargo metadata" >&2
        exit 1
    fi
    dirname "$manifest"
}

# Value of a `#define NAME value` line.
define_of() {
    sed -n "s/^#define[[:space:]]\{1,\}$2[[:space:]]\{1,\}//p" "$1" | head -n 1 | tr -d '"()' \
        | sed 's/[[:space:]]*$//'
}

freetype_version() {
    local h="$1/include/freetype/freetype.h"
    echo "$(define_of "$h" FREETYPE_MAJOR).$(define_of "$h" FREETYPE_MINOR).$(define_of "$h" FREETYPE_PATCH)"
}

# generate PLATFORM FEATURES: writes the notices of the PLATFORM (linux or windows) build with
# FEATURES to $tmp.
generate() {
    local platform="$1" features="$2"
    local feature_args=() target_args=() system
    if [ -n "$features" ]; then
        feature_args=(--features "$features")
    fi
    case "$platform" in
        linux) system="Linux x86_64" ;;
        windows)
            system="Windows x86_64"
            target_args=(--target x86_64-pc-windows-msvc)
            ;;
    esac
    local mupdf_sys default_fonts llama_sys mupdf_src third
    mupdf_sys="$(crate_dir mupdf-sys)"
    default_fonts="$(crate_dir epaint_default_fonts)"
    mupdf_src="$mupdf_sys/mupdf"
    third="$mupdf_src/thirdparty"

    local mupdf_version mupdf_freetype jbig2dec lcms_raw lcms2 libjpeg openjpeg zlib harfbuzz
    mupdf_version="$(define_of "$mupdf_src/include/mupdf/fitz/version.h" FZ_VERSION)"
    mupdf_freetype="$(freetype_version "$third/freetype")"
    jbig2dec="$(define_of "$third/jbig2dec/jbig2.h" JBIG2_VERSION_MAJOR).$(define_of "$third/jbig2dec/jbig2.h" JBIG2_VERSION_MINOR)"
    lcms_raw="$(define_of "$third/lcms2/include/lcms2mt.h" LCMS_VERSION | sed 's/ - 2000//')"
    lcms2="$((lcms_raw / 1000)).$(((lcms_raw % 1000) / 10))"
    libjpeg="$(define_of "$third/libjpeg/jversion.h" JVERSION | awk '{ print $1 }')"
    openjpeg="$(grep -rh '#define OPJ_PACKAGE_VERSION' "$third/openjpeg" | head -n 1 | sed 's/.*"\(.*\)".*/\1/')"
    zlib="$(define_of "$third/zlib/zlib.h" ZLIB_VERSION)"
    harfbuzz="$(define_of "$third/harfbuzz/src/hb-version.h" HB_VERSION_STRING)"
    local mupdf_sys_version default_fonts_version
    mupdf_sys_version="$(basename "$mupdf_sys" | sed 's/^mupdf-sys-//')"
    default_fonts_version="$(basename "$default_fonts" | sed 's/^epaint_default_fonts-//')"

    local value
    for value in "$mupdf_version" "$mupdf_freetype" "$jbig2dec" "$lcms2" "$libjpeg" "$openjpeg" "$zlib" \
        "$harfbuzz"; do
        if [ -z "$value" ] || [[ "$value" == *..* ]]; then
            echo "third-party-notices.sh: could not read a bundled library version (got '$value')" >&2
            exit 1
        fi
    done

    # The base 14 fonts are compiled in unless mupdf-sys prunes them (feature base14-fonts).
    local base14
    base14="$(cd "$mupdf_src/resources/fonts/urw" && ls -- *.cff | grep -v '^NimbusBoxes' | sed 's/\.cff$//' \
        | LC_ALL=C sort | paste -sd, | sed 's/,/, /g')"

    # Package name and version, license, repository and features of every crate in the build.
    local tree
    tree="$(cargo tree --color never --locked -p refdesk "${feature_args[@]}" "${target_args[@]}" \
        -e normal,no-proc-macro --prefix none --format '{p}|{l}|{r}|{f}' \
        | sed 's/ (\*)$//; s/ (proc-macro)//' \
        | sed -E 's# \([^)]*/(vendor/[^)/]+)\)\|# (patched copy in \1)|#')"
    # features_of CRATE: the features of CRATE in this build (empty when it is not in it).
    features_of() {
        printf '%s\n' "$tree" | sed -n "s/^$1 v[^|]*|[^|]*|[^|]*|//p" | head -n 1
    }
    in_build() {
        printf '%s\n' "$tree" | grep -q "^$1 v"
    }

    # The table below lists what MuPDF compiles in with mupdf-sys' format features off, except
    # `html` (which adds HarfBuzz and Gumbo) and `svg` (no library) for Markdown documents. Stop if
    # another feature that adds libraries (MuJS, Brotli, extract, ...) gets switched on.
    # On Windows mupdf-sys builds MuPDF's Visual Studio projects, which put more libraries into
    # the static libraries (MuJS, Brotli, Tesseract, Leptonica, extract, ...); with these features
    # nothing references them and the linker leaves them out (checked with the strings of
    # refdesk.exe, docs/ARCHITECTURE.md §9).
    local sys_features html=0 feature
    sys_features="$(features_of mupdf-sys)"
    for feature in ${sys_features//,/ }; do
        case "$feature" in
            base14-fonts | zerocopy | svg) ;;
            html) html=1 ;;
            *)
                echo "third-party-notices.sh: mupdf-sys feature '$feature' is on; update the MuPDF table" >&2
                exit 1
                ;;
        esac
    done

    local mupdf_parts html_rows
    if [ "$html" = 1 ]; then
        mupdf_parts="Its HTML and SVG parts are compiled in (they lay out Markdown documents); its XPS,
CBZ, image, EPUB, JavaScript, Brotli and DOCX parts are switched off, so only the libraries
below are compiled into the executable."
        html_rows="| HarfBuzz (MuPDF's copy) | $harfbuzz | MIT (\"Old MIT\") | https://harfbuzz.github.io/ |
| Gumbo HTML5 parser (Artifex's copy) | as in MuPDF $mupdf_version (\`thirdparty/gumbo-parser\`) | Apache-2.0 | https://github.com/ArtifexSoftware/thirdparty-gumbo-parser |
"
    else
        mupdf_parts="Its XPS, SVG, CBZ, image, HTML, EPUB, JavaScript, Brotli and DOCX parts are switched off, so
only the libraries below are compiled into the executable."
        html_rows=""
    fi

    # On Windows mupdf-sys builds MuPDF's Visual Studio projects. libmupdf.vcxproj defines
    # HAVE_TESSERACT and HAVE_LEPTONICA and takes libtesseract and libleptonica into libmupdf.lib;
    # MuPDF code that refdesk links references the OCR code, so both end up in refdesk.exe (its
    # strings show Tesseract's classes and Leptonica's function names, WP-105). The other libraries of those
    # projects (MuJS, Brotli, extract, zxing-cpp, zint) are not referenced and left out.
    local ocr_parts="" ocr_rows=""
    if [ "$platform" = windows ]; then
        local tesseract leptonica
        tesseract="$(define_of "$mupdf_src/scripts/tesseract/tesseract/version.h" TESSERACT_VERSION_STR)"
        leptonica="$(define_of "$third/leptonica/src/allheaders.h" LIBLEPT_MAJOR_VERSION).$(define_of "$third/leptonica/src/allheaders.h" LIBLEPT_MINOR_VERSION).$(define_of "$third/leptonica/src/allheaders.h" LIBLEPT_PATCH_VERSION)"
        for value in "$tesseract" "$leptonica"; do
            if [ -z "$value" ] || [[ "$value" == *..* ]]; then
                echo "third-party-notices.sh: could not read the Tesseract or Leptonica version (got '$value')" >&2
                exit 1
            fi
        done
        ocr_parts="
On Windows MuPDF is built with its Visual Studio projects, which also compile in its text
recognition (OCR) libraries, Tesseract and Leptonica. refdesk does not use them."
        ocr_rows="| Tesseract OCR (Artifex's copy) | $tesseract (as in MuPDF $mupdf_version, \`thirdparty/tesseract\`) | Apache-2.0 | https://github.com/tesseract-ocr/tesseract |
| Leptonica | $leptonica | BSD-2-Clause (Leptonica license, Copyright (C) 2001 Leptonica) | https://github.com/DanBloomberg/leptonica |
"
    fi

    # freetype-sys comes with font-kit, which only Linux uses (Windows finds fonts with DirectWrite).
    local freetype_text=""
    if in_build freetype-sys; then
        local freetype_sys crate_freetype freetype_sys_version
        freetype_sys="$(crate_dir freetype-sys)"
        crate_freetype="$(freetype_version "$freetype_sys/freetype2")"
        freetype_sys_version="$(basename "$freetype_sys" | sed 's/^freetype-sys-//')"
        if [ -z "$crate_freetype" ] || [[ "$crate_freetype" == *..* ]]; then
            echo "third-party-notices.sh: could not read freetype-sys' FreeType version" >&2
            exit 1
        fi
        freetype_text="The \`freetype-sys\` crate $freetype_sys_version (used by font-kit to find system fonts) compiles
another copy of FreeType $crate_freetype into the executable, also under the FreeType License.

"
    fi

    local font_finder="fontconfig"
    if [ "$platform" = windows ]; then
        font_finder="DirectWrite"
    fi

    # Windows only: llama.cpp (whose crate's license covers only the bindings) and the Microsoft
    # runtime libraries that the Windows bundles put next to refdesk.exe (scripts/package-windows.ps1).
    local windows_text=""
    if [ "$platform" = windows ]; then
        if in_build llama-cpp-sys-2; then
            local llama_sys llama_copyright vulkan_text=""
            llama_sys="$(crate_dir llama-cpp-sys-2)"
            llama_copyright="$(grep -m 1 '^Copyright' "$llama_sys/llama.cpp/LICENSE")"
            if [ -z "$llama_copyright" ]; then
                echo "third-party-notices.sh: no copyright line in llama.cpp's LICENSE" >&2
                exit 1
            fi
            if [[ ",$(features_of llama-cpp-sys-2)," == *,vulkan,* ]]; then
                vulkan_text="
Its Vulkan backend is compiled with the Vulkan-Hpp and Vulkan headers of the Vulkan SDK (Apache-2.0
OR MIT, https://github.com/KhronosGroup/Vulkan-Hpp). The Vulkan loader (\`vulkan-1.dll\`) is not
included: it comes with the graphics driver."
            fi
            windows_text+="
## The translation engine

The \`llama-cpp-sys-2\` crate $(basename "$llama_sys" | sed 's/^llama-cpp-sys-2-//') compiles llama.cpp and its ggml library into the executable
(MIT, $llama_copyright, https://github.com/ggml-org/llama.cpp).$vulkan_text
"
        fi
        windows_text+="
## Microsoft Visual C++ runtime

The Windows downloads (the installer and the zip file) put \`MSVCP140.dll\`, \`VCRUNTIME140.dll\` and
\`VCRUNTIME140_1.dll\` next to \`refdesk.exe\`. They are the Microsoft Visual C++ runtime, Copyright ©
Microsoft Corporation, redistributed unchanged as Distributable Code under the Microsoft Visual
Studio license terms (https://learn.microsoft.com/visualstudio/releases/2022/redistribution). They
belong to the compiler, not to refdesk (System Libraries in the sense of section 1 of the AGPL), and
are not covered by refdesk's license.
"
    fi

    local crates crate_count tree_command="cargo tree -p refdesk -e normal,no-proc-macro"
    if [ "$platform" = windows ]; then
        tree_command="cargo tree -p refdesk --target x86_64-pc-windows-msvc -e normal,no-proc-macro"
    fi
    crates="$(printf '%s\n' "$tree" | cut -d'|' -f1-3 | grep -v '^refdesk\(-core\)\? v' | LC_ALL=C sort -u)"
    crate_count="$(printf '%s\n' "$crates" | grep -c .)"

    {
        cat <<EOF
# Third-party notices

The refdesk executable ($system, default features${features:+; here with features \`$features\`})
contains the following software besides refdesk itself. refdesk is licensed under the
GNU Affero General Public License v3.0 or later (\`LICENSE\`); the source code of everything
listed here is available at the given locations or from crates.io.

This file is generated by \`scripts/third-party-notices.sh\`. Do not edit it by hand.

## MuPDF and the libraries it compiles in

MuPDF is compiled from source by the \`mupdf-sys\` crate $mupdf_sys_version (features: ${sys_features:-none}).
$mupdf_parts$ocr_parts

| Component | Version | License | Source |
|---|---|---|---|
| MuPDF | $mupdf_version | AGPL-3.0-or-later | https://mupdf.com/ (Artifex Software, Inc.) |
| FreeType (MuPDF's copy) | $mupdf_freetype | FTL (FreeType License; dual-licensed FTL or GPL-2.0-or-later) | https://freetype.org/ |
| jbig2dec | $jbig2dec | AGPL-3.0-or-later | https://jbig2dec.com/ |
| lcms2mt (Little CMS, Artifex thread-safe fork) | $lcms2 | MIT | https://github.com/ArtifexSoftware/thirdparty-lcms2 |
| libjpeg (Independent JPEG Group) | $libjpeg | IJG | https://ijg.org/ |
| OpenJPEG | $openjpeg | BSD-2-Clause | https://www.openjpeg.org/ |
| zlib | $zlib | Zlib | https://zlib.net/ |
${html_rows}${ocr_rows}
${freetype_text}Portions of this software are copyright © The FreeType Project (https://freetype.org/).
All rights reserved.

This software is based in part on the work of the Independent JPEG Group.

## Fonts

| Fonts | Where from | License |
|---|---|---|
| URW++ base 14 fonts: $base14 | MuPDF $mupdf_version (\`resources/fonts/urw\`), Copyright URW++ Design & Development | AGPL-3.0, as distributed by Artifex with MuPDF |
| Ubuntu Light | \`epaint_default_fonts\` $default_fonts_version (egui's built-in fonts) | Ubuntu Font Licence 1.0 |
| Hack Regular | \`epaint_default_fonts\` $default_fonts_version | MIT (Hack), Bitstream Vera License (Bitstream Vera Sans Mono) |
| Noto Emoji Regular | \`epaint_default_fonts\` $default_fonts_version | OFL-1.1 |
| emoji-icon-font, egui-icons (a subset of it) | \`epaint_default_fonts\` $default_fonts_version | MIT (Copyright 2014 John Slegers) |

Other fonts (for example Korean text) are not bundled; they are found on the system through
$font_finder at run time.
${windows_text}
## Rust crates

$crate_count crates, from \`$tree_command\`. License texts and
copyright notices are in each crate's source package.

| Crate | Version | License | Repository |
|---|---|---|---|
EOF
        printf '%s\n' "$crates" | while IFS='|' read -r pkg license repo; do
            # Crate names have no spaces: the first " v" separates the version (which may carry a
            # note such as "(patched copy in vendor/…)" for a crate from [patch.crates-io]).
            name="${pkg%% v*}"
            version="${pkg#* v}"
            printf '| %s | %s | %s | %s |\n' "$name" "$version" "${license:-see the crate}" "${repo:-—}"
        done
    } >"$tmp"
    generated_count="$crate_count"
}

# write_or_check PLATFORM FEATURES FILE
write_or_check() {
    local out="$root/$3"
    generate "$1" "$2"
    if [ "$check" -eq 1 ]; then
        if ! diff -u "$out" "$tmp"; then
            echo "third-party-notices.sh: $3 is out of date; run scripts/third-party-notices.sh" >&2
            exit 1
        fi
        echo "third-party-notices.sh: $3 is up to date"
    else
        cp "$tmp" "$out"
        echo "third-party-notices.sh: wrote $3 ($generated_count crates)"
    fi
}

write_or_check linux "$features" THIRD-PARTY-NOTICES.md
write_or_check windows "$windows_features" THIRD-PARTY-NOTICES-windows.md
