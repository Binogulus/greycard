#!/bin/sh
# Build the release package from an existing release build.
#
#     cargo build --release -p greycard-ui -p greycard-cli
#     scripts/package.sh [version]
#
# The version comes from cargo metadata; the release workflow passes the
# tag with its leading v stripped, and an argument that disagrees with
# the workspace is an error rather than a mislabelled package. The
# result is target/dist/greycard-<version>-<arch>-<os>.tar.gz, or
# .zip on Windows, one per host it is rolled on, and each is laid
# out so that unpacking it and running the installer beside it puts
# everything where that desktop expects it:
#
#   Linux    bin/ with the two binaries and the library, share/ with
#            the desktop entry and the icon. On ARM64 (aarch64-linux)
#            the library is made from pyke's one build for that
#            target, which carries the CPU's execution provider alone,
#            so there is no Dawn beside it and the models run on the
#            CPU.
#   macOS    greycard.app, a bundle with both binaries and the library
#            in Contents/MacOS and the icons in Contents/Resources, so
#            it can go into Applications and be opened like any app.
#            install.sh links the command line out of it. The sidecar
#            gets its own .icns beside the app's, for Info.plist's
#            document types. On an Intel Mac (x86_64-macos) the
#            library is our own build of ONNX Runtime with Core ML and
#            without WebGPU, which scripts/ort-intel-mac.sh puts where
#            ort-dylib.sh would, and there is no Dawn beside it.
#   Windows  bin/ with the two binaries, the three DLLs and the
#            sidecar icon; install.cmd, uninstall.cmd, register.cmd
#            and unregister.cmd beside it rather than install.sh.
#            The archive is a .zip: Windows 10's Explorer opens one
#            by double-click and does not open a .tar.gz at all.
#            On ARM64 (aarch64-windows) bin/ has no ONNX Runtime,
#            Dawn, or DXC: pyke's only build for that target carries
#            DirectML, which greycard does not use, and none carries
#            WebGPU, so there is nothing to make ours from. The models
#            run on Microsoft's CPU-only runtime, which greycard offers
#            to fetch into the model store on first use, and the Visual
#            C++ runtime comes from the arm64 redistributable rather
#            than the x64 one, four DLLs rather than five.
#            scripts/windows-setup.ps1 then compiles the installer,
#            greycard-<version>-<arch>-windows-setup.exe, from the
#            same staging directory.
#
# Each has LICENSE, THIRD-PARTY-NOTICES (scripts/notices.sh, which
# needs cargo-about), and README.md at its top; greycard.app has the
# first two in Contents/Resources as well.
#
# The libraries we ship are ONNX Runtime, Dawn and, on Windows, the
# two DXC ones Dawn loads by name. The binaries link neither ONNX
# Runtime nor Dawn: greycard-ai loads ONNX Runtime the first time a
# model is asked for, from beside the executable, and it brings Dawn
# in as its own dependency, so a processor the prebuilt runtime cannot
# run on still starts the editor (the AI features off, and said).
# scripts/ort-dylib.sh makes the runtime library from pyke's static
# build and leaves it, with Dawn, in target/release: libonnxruntime.so
# and libwebgpu_dawn.so on Linux, the same as .dylib on macOS,
# onnxruntime.dll and webgpu_dawn.dll on Windows. On Windows Dawn
# calls LoadLibrary on dxcompiler.dll and dxil.dll to compile shaders
# for the D3D12 backend, and those come from the same bundle; shipping
# without them leaves a package whose WebGPU fails on the machine it
# is unpacked on. The build leaves symlinks to them there on a host
# that can make one, so they are copied dereferenced and the archive
# stands alone. ONNX Runtime carries $ORIGIN (@loader_path on macOS)
# on its runpath to find Dawn, and the binaries look for it beside
# themselves, so beside them is where both have to land; Windows
# resolves Dawn from the executable's directory on its own.

set -eu

cd "$(dirname "$0")/.."

meta=$(cargo metadata --format-version 1 --no-deps)
if command -v jq >/dev/null 2>&1; then
    crate=$(printf '%s' "$meta" |
        jq -r '.packages[] | select(.name == "greycard-ui") | .version')
else
    crate=$(printf '%s' "$meta" | tr '{' '\n' |
        sed -n 's/.*"name":"greycard-ui","version":"\([^"]*\)".*/\1/p' |
        head -n 1)
fi
if [ -z "$crate" ]; then
    echo "package.sh: cargo metadata has no version for greycard-ui" >&2
    exit 1
fi

# An argument has to agree with what was built. Otherwise a tag could
# put its own number on a tarball whose binaries print another one.
version=${1:-$crate}
if [ "$version" != "$crate" ]; then
    echo "package.sh: asked to package $version, but the workspace is at" \
        "$crate." >&2
    echo "  Bump the crate versions to match the tag, or drop the" \
        "argument." >&2
    exit 1
fi

# The host's triple names the package and the shared libraries.
host=$(rustc -vV | sed -n 's/^host: //p')
arch=${host%%-*}
case "$host" in
# pyke's ARM64 Linux build is the CPU's alone, so no Dawn; see above.
aarch64-*-linux-*) os=linux; libs="libonnxruntime.so"; exe= ;;
*-linux-*) os=linux; libs="libonnxruntime.so libwebgpu_dawn.so"; exe= ;;
# Our own runtime on an Intel Mac, without WebGPU, so no Dawn; see above.
x86_64-*-darwin*) os=macos; libs="libonnxruntime.dylib"; exe= ;;
*-darwin*) os=macos; libs="libonnxruntime.dylib libwebgpu_dawn.dylib"; exe= ;;
# No runtime of ours on Windows on ARM, so nothing beside the
# binaries; see above.
aarch64-*-windows-*) os=windows; libs=; exe=.exe ;;
# Dawn loads the two DXC libraries by name at runtime; see above.
*-windows-*) os=windows; libs="onnxruntime.dll webgpu_dawn.dll dxcompiler.dll dxil.dll"; exe=.exe ;;
*)
    echo "package.sh: no package layout for host $host" >&2
    exit 1
    ;;
esac

name="greycard-$version-$arch-$os"
build=target/release
stage="target/dist/$name"

# -e follows the link, so a library symlink left pointing into a
# target/ort-dylib that has since been cleared fails here rather than
# silently shipping nothing.
for f in "$build/greycard-ui$exe" "$build/greycard$exe"; do
    if [ ! -e "$f" ]; then
        echo "package.sh: $f is missing; run cargo build --release first" >&2
        exit 1
    fi
done
for l in $libs; do
    if [ ! -e "$build/$l" ]; then
        if [ "$host" = x86_64-apple-darwin ]; then
            fill=scripts/ort-intel-mac.sh
        else
            fill=scripts/ort-dylib.sh
        fi
        echo "package.sh: $build/$l is missing; run $fill release first" >&2
        exit 1
    fi
done

# A command tried three times, a minute apart. A signature with a
# secure timestamp asks Apple's timestamp server, which is down now
# and then ("The timestamp service is not available"), and hdiutil
# on a hosted Mac runner fails one image in a few with the disk busy.
tried() {
    try=1
    while ! "$@"; do
        if [ "$try" -ge 3 ]; then
            echo "package.sh: $1 failed $try times" >&2
            exit 1
        fi
        try=$((try + 1))
        echo "$1 failed; trying again in a minute" >&2
        sleep 60
    done
}

# Notarization, with MACOS_NOTARY_PROFILE naming a notarytool keychain
# profile (xcrun notarytool store-credentials), and
# MACOS_NOTARY_KEYCHAIN the keychain it is in when that is not the
# login one. The app is notarized, and then the disk image it goes out
# in. The submit and the wait are apart: the wait can run long (the
# first submissions from an account took over an hour) and a dropped
# connection ends it while Apple goes on with the submission, so a
# failed wait is tried again rather than the upload.
notarize() {
    if [ -z "${MACOS_SIGN_IDENTITY:-}" ]; then
        echo "package.sh: MACOS_NOTARY_PROFILE needs MACOS_SIGN_IDENTITY;" \
            "Apple will not notarize an ad-hoc signature" >&2
        exit 1
    fi
    set -- "$1" --keychain-profile "$MACOS_NOTARY_PROFILE"
    if [ -n "${MACOS_NOTARY_KEYCHAIN:-}" ]; then
        set -- "$@" --keychain "$MACOS_NOTARY_KEYCHAIN"
    fi
    file=$1
    shift
    result=$(xcrun notarytool submit "$file" "$@" --output-format json)
    id=$(printf '%s' "$result" | sed -n 's/.*"id" *: *"\([^"]*\)".*/\1/p')
    if [ -z "$id" ]; then
        echo "package.sh: notarytool gave no submission id: $result" >&2
        exit 1
    fi
    echo "notarization of ${file##*/} submitted as $id"
    tries=0
    while :; do
        result=$(xcrun notarytool wait "$id" "$@" --timeout 2h \
            --output-format json) || true
        printf '%s' "$result" | grep -q '"status"' && break
        tries=$((tries + 1))
        if [ "$tries" -ge 5 ]; then
            echo "package.sh: gave up waiting on $id; check it with" \
                "xcrun notarytool info $id" >&2
            exit 1
        fi
        echo "notarytool wait failed; trying again in a minute" >&2
        sleep 60
    done
    echo "notarytool: $result"
    if ! printf '%s' "$result" | grep -q '"status" *: *"Accepted"'; then
        echo "package.sh: notarization was not accepted; Apple's log:" >&2
        xcrun notarytool log "$id" "$@" >&2
        exit 1
    fi
}

# The staple fetches the ticket from Apple's CDN, which drops the
# connection now and then (error 68, "the network connection was
# lost") minutes after the notarization itself was accepted.
staple() {
    tries=0
    until xcrun stapler staple "$1"; do
        tries=$((tries + 1))
        if [ "$tries" -ge 5 ]; then
            echo "package.sh: could not staple ${1##*/}" >&2
            exit 1
        fi
        echo "stapler failed; trying again in a minute" >&2
        sleep 60
    done
}

rm -rf "$stage" "target/dist/$name.tar" "target/dist/$name.tar.gz" \
    "target/dist/$name.zip" "target/dist/$name.dmg"
mkdir -p "$stage"

# The third-party notices, made from this tree by scripts/notices.sh
# (which needs cargo-about; it says how to get it) and shipped beside
# LICENSE: at the top of the archive, and inside the app on a Mac.
scripts/notices.sh "$stage/THIRD-PARTY-NOTICES"

if [ "$os" = macos ]; then
    # The bundle. Both binaries sit in Contents/MacOS beside the one
    # copy of ONNX Runtime and Dawn (no Dawn on an Intel Mac), since
    # each looks for the runtime beside itself and the runtime finds
    # Dawn through @loader_path.
    app="$stage/greycard.app/Contents"
    mkdir -p "$app/MacOS" "$app/Resources"
    cp "$build/greycard-ui" "$build/greycard" "$app/MacOS/"
    for l in $libs; do cp -L "$build/$l" "$app/MacOS/"; done
    chmod 0755 "$app/MacOS/greycard-ui" "$app/MacOS/greycard"
    for l in $libs; do chmod 0644 "$app/MacOS/$l"; done
    sed "s/@VERSION@/$version/g" packaging/Info.plist > "$app/Info.plist"

    # The license and the notices inside the bundle too, since the disk
    # image carries the app alone; sealed by the signature below.
    cp LICENSE "$stage/THIRD-PARTY-NOTICES" "$app/Resources/"

    # The icon, rasterized from the SVG by sips at each size an icns
    # holds, and folded by iconutil. Both ship with macOS. The sidecar
    # gets the same treatment from its own SVG, so Info.plist's .gcd
    # document type has an icon of its own rather than the app's —
    # the same two-cards-on-a-document mark Linux and Windows use for
    # it.
    for icon in greycard application-x-greycard-edit; do
        iconset="target/dist/$icon.iconset"
        rm -rf "$iconset"
        mkdir -p "$iconset"
        for px in 16 32 128 256 512; do
            sips -s format png -z "$px" "$px" "assets/icon/$icon.svg" \
                --out "$iconset/icon_${px}x${px}.png" >/dev/null
            double=$((px * 2))
            sips -s format png -z "$double" "$double" "assets/icon/$icon.svg" \
                --out "$iconset/icon_${px}x${px}@2x.png" >/dev/null
        done
        iconutil -c icns "$iconset" -o "$app/Resources/$icon.icns"
        rm -rf "$iconset"
    done

    # The signature. With MACOS_SIGN_IDENTITY set (the release workflow
    # sets it to the Developer ID), each piece is signed inside out,
    # the libraries and the command line before the bundle that seals
    # them, under the hardened runtime and with a secure timestamp,
    # which notarization refuses to go without. Without it, an ad-hoc
    # signature over the whole bundle: the linker already signed each
    # binary that way, which Apple silicon insists on, and this seals
    # Info.plist and the resources with them, but a download of it is
    # stopped by Gatekeeper.
    if [ -n "${MACOS_SIGN_IDENTITY:-}" ]; then
        for f in $libs greycard; do
            tried codesign --force --options runtime --timestamp \
                --sign "$MACOS_SIGN_IDENTITY" "$app/MacOS/$f"
        done
        tried codesign --force --options runtime --timestamp \
            --sign "$MACOS_SIGN_IDENTITY" "$stage/greycard.app"
        codesign --verify --strict --deep "$stage/greycard.app"
    else
        codesign --force --deep --sign - "$stage/greycard.app"
    fi

    # Notarized, with the ticket stapled inside the bundle, where it
    # survives the tarball and lets Gatekeeper pass the app with no
    # network. Apple takes an app as a zip.
    if [ -n "${MACOS_NOTARY_PROFILE:-}" ]; then
        zip="target/dist/$name-notarize.zip"
        rm -f "$zip"
        ditto -c -k --keepParent "$stage/greycard.app" "$zip"
        notarize "$zip"
        rm -f "$zip"
        staple "$stage/greycard.app"
        spctl --assess --type execute --verbose=2 "$stage/greycard.app"
    fi
else
    mkdir -p "$stage/bin"
    cp "$build/greycard-ui$exe" "$build/greycard$exe" "$stage/bin/"
    for l in $libs; do cp -L "$build/$l" "$stage/bin/"; done
    chmod 0755 "$stage/bin/greycard-ui$exe" "$stage/bin/greycard$exe"
    for l in $libs; do chmod 0644 "$stage/bin/$l"; done
    if [ "$os" = linux ]; then
        mkdir -p "$stage/share/applications" \
            "$stage/share/icons/hicolor/scalable/apps" \
            "$stage/share/icons/hicolor/scalable/mimetypes" \
            "$stage/share/mime/packages"
        cp assets/greycard.desktop "$stage/share/applications/"
        cp assets/icon/greycard.svg "$stage/share/icons/hicolor/scalable/apps/"
        cp assets/icon/application-x-greycard-edit.svg "$stage/share/icons/hicolor/scalable/mimetypes/"
        cp packaging/linux/greycard.xml "$stage/share/mime/packages/"
    fi
    if [ "$os" = windows ]; then
        # The sidecar's icon is the one .ico that has to be on disk:
        # register.cmd points the .gcd document type at it, while the
        # app's own icon is read out of greycard-ui.exe, which carries
        # it as a resource. It sits in bin/ beside the binaries so the
        # installer moves one directory and register.cmd finds it
        # whether it is run from the unpacked archive or the installed
        # copy.
        cp assets/icon/application-x-greycard-edit.ico "$stage/bin/"

        # The Visual C++ runtime, beside the binaries. Windows ships
        # the UCRT but not this: a machine that has never had a Visual
        # Studio redistributable on it answers greycard-ui.exe with a
        # "VCRUNTIME140.dll was not found" box and no other clue, and
        # the redistributable is common enough that the machine it was
        # built on will never show that. On x64 the five are what the
        # two binaries, ONNX Runtime, and Dawn import between them (the
        # runtime is built /MD against the same DLLs, and these five
        # already covered it when the binaries linked it in), and they
        # are closed under their own imports; app-local is a deployment
        # Microsoft's redistributable licence allows, and these come
        # from the toolset's own Redist directory rather than from
        # System32, which is the installed copy and not ours to hand
        # on. Set VCREDIST_DIR to point somewhere else, or
        # GREYCARD_SKIP_VCREDIST=1 to roll a package without them and
        # take the prerequisite back on. An ARM64 build takes four out
        # of the arm64 directory beside the x64 one: the same less
        # vcruntime140_1.dll, which holds the x64-only exception
        # handler (__CxxFrameHandler4) and is in the x64
        # redistributable alone. Microsoft's own runtime, fetched
        # later, imports from among the four too (vcruntime140,
        # msvcp140, and msvcp140_1).
        case "$arch" in
        aarch64)
            redist_arch=arm64
            redist_dlls="msvcp140.dll msvcp140_1.dll msvcp140_atomic_wait.dll vcruntime140.dll"
            ;;
        *)
            redist_arch=x64
            redist_dlls="msvcp140.dll msvcp140_1.dll msvcp140_atomic_wait.dll vcruntime140.dll vcruntime140_1.dll"
            ;;
        esac
        if [ -z "${GREYCARD_SKIP_VCREDIST:-}" ]; then
            vcredist=${VCREDIST_DIR:-}
            if [ -z "$vcredist" ]; then
                vswhere="/c/Program Files (x86)/Microsoft Visual Studio/Installer/vswhere.exe"
                if [ -x "$vswhere" ]; then
                    vsroot=$("$vswhere" -latest -products '*' \
                        -property installationPath 2>/dev/null | tr -d '\r')
                    [ -n "$vsroot" ] && vsroot=$(cygpath -u "$vsroot" 2>/dev/null ||
                        printf '%s' "$vsroot")
                    # Last match wins: the versions sort as 14.NN, so
                    # that is the newest, which is the toolset rustc
                    # picked to link with.
                    for d in "$vsroot"/VC/Redist/MSVC/*/"$redist_arch"/Microsoft.VC*.CRT; do
                        [ -d "$d" ] && vcredist=$d
                    done
                fi
            fi
            if [ -z "$vcredist" ] || [ ! -d "$vcredist" ]; then
                echo "package.sh: no $redist_arch Visual C++ redistributable directory found." >&2
                echo "  Set VCREDIST_DIR to a Microsoft.VC*.CRT folder, or" >&2
                echo "  GREYCARD_SKIP_VCREDIST=1 to ship without it." >&2
                exit 1
            fi
            for l in $redist_dlls; do
                if [ ! -f "$vcredist/$l" ]; then
                    echo "package.sh: $vcredist has no $l, one of the" \
                        "$redist_arch Visual C++ runtime DLLs the package ships." >&2
                    echo "  Point VCREDIST_DIR at a Microsoft.VC*.CRT folder that" \
                        "has it, or set GREYCARD_SKIP_VCREDIST=1." >&2
                    exit 1
                fi
                cp "$vcredist/$l" "$stage/bin/"
                chmod 0644 "$stage/bin/$l"
            done
            echo "Visual C++ runtime from $vcredist"
        fi

        # Our two executables as SignPath signed them, in place of the
        # build's, when WINDOWS_SIGNED_DIR names the directory they came
        # back to: scripts/signpath.sh rolls the package a second time
        # that way. Unset, they go out unsigned.
        if [ -n "${WINDOWS_SIGNED_DIR:-}" ]; then
            cp "$WINDOWS_SIGNED_DIR/greycard-ui.exe" "$WINDOWS_SIGNED_DIR/greycard.exe" \
                "$stage/bin/"
        fi
    fi
fi

if [ "$os" = windows ]; then
    cp packaging/windows/install.cmd packaging/windows/uninstall.cmd \
        packaging/windows/install.ps1 packaging/windows/register.cmd \
        packaging/windows/unregister.cmd "$stage/"
else
    cp packaging/install.sh packaging/uninstall.sh "$stage/"
    chmod 0755 "$stage/install.sh" "$stage/uninstall.sh"
fi
cp LICENSE README.md "$stage/"

# Anything the binaries want beyond the base system a desktop already
# has would be a surprise at unpack time, so print the list into the
# build log where it can be read after the fact.
if [ "$os" = macos ]; then
    echo "shared libraries:"
    otool -L "$app/MacOS/greycard-ui" | sed 's/^/  ui  /'
    otool -L "$app/MacOS/greycard" | sed 's/^/  cli /'
    otool -L "$app/MacOS/libonnxruntime.dylib" | sed 's/^/  ort /'
    # A Mac has no package manager to fill in a missing library, so
    # anything outside the system and the bundle stops the package.
    # v0.1.0 went out linked to Homebrew's lcms2 and ran only on Macs
    # that happened to have it.
    stray=$(for f in greycard-ui greycard $libs; do
        otool -L "$app/MacOS/$f" | tail -n +2 | awk '{ print $1 }'
    done | grep -Ev '^(/usr/lib/|/System/Library/|@rpath/|@executable_path/)' |
        sort -u) || true
    if [ -n "$stray" ]; then
        echo "package.sh: the bundle links libraries a Mac will not have:" >&2
        printf '  %s\n' $stray >&2
        exit 1
    fi
elif command -v ldd >/dev/null 2>&1; then
    echo "shared libraries:"
    ldd "$stage/bin/greycard-ui$exe" | sed 's/^/  ui  /'
    ldd "$stage/bin/greycard$exe" | sed 's/^/  cli /'
    if [ "$os" = linux ]; then
        ldd "$stage/bin/libonnxruntime.so" | sed 's/^/  ort /'
    fi
fi

# Nothing about who rolled this or when belongs in the archive: names
# sorted, owner root, and the commit's own date on every entry, so two
# builds of the same commit come out byte for byte the same. GNU tar
# has flags for all of that and bsdtar, which macOS ships, has
# different ones for some and none for the rest, so the parts both can
# do are done the same way: the entries come from a sorted list rather
# than a directory walk, and the date is put on the files themselves
# rather than passed to tar. ustar is the one format both write
# without extended headers, and gzip -n keeps the timestamp out of the
# compressed header too. Windows gets a .zip instead, written by
# scripts/zip.ps1, which takes the same care for the same reason.
mtime=$(TZ=UTC git log -1 --date=format-local:%Y%m%d%H%M.%S --format=%cd \
    2>/dev/null) || mtime=
[ -n "$mtime" ] || mtime=197001010000.00
if [ "$os" = windows ]; then
    # A zip carries no ownership or permission bits to normalize, so
    # the date is all there is to pin, and it goes in as ISO 8601
    # rather than touch's format. Nothing is touched first: zip.ps1
    # stamps every entry itself and never reads a file's own mtime.
    iso=$(TZ=UTC git log -1 --date=format-local:%Y-%m-%dT%H:%M:%SZ \
        --format=%cd 2>/dev/null) || iso=
    # The floor a zip's MS-DOS timestamps can hold, for a tree with
    # no commits; zip.ps1 clamps to the same date.
    [ -n "$iso" ] || iso=1980-01-01T00:00:00Z
    powershell -NoProfile -ExecutionPolicy Bypass -File scripts/zip.ps1 \
        -Source "target/dist/$name" \
        -Destination "target/dist/$name.zip" -Date "$iso"
    echo "target/dist/$name.zip"
    exit 0
fi

if [ "$os" = macos ]; then
    # Extended attributes would come along as ._ entries otherwise.
    xattr -cr "$stage"
fi
find "$stage" -exec env TZ=UTC touch -t "$mtime" {} +
(cd target/dist && find "$name" | LC_ALL=C sort) > "target/dist/$name.list"
if tar --version 2>/dev/null | grep -q GNU; then
    tar --format=ustar --no-recursion --owner=0 --group=0 --numeric-owner \
        -cf "target/dist/$name.tar" -C target/dist -T "target/dist/$name.list"
else
    COPYFILE_DISABLE=1 tar --format ustar -n --uid 0 --gid 0 \
        --uname '' --gname '' --no-xattrs --no-mac-metadata \
        -cf "target/dist/$name.tar" -C target/dist -T "target/dist/$name.list"
fi
rm -f "target/dist/$name.list"
gzip -9nf "target/dist/$name.tar"
echo "target/dist/$name.tar.gz"

# The disk image, the Mac's usual download, beside the tarball rather
# than instead of it: the app and a link to Applications to drag it
# onto, and nothing else, since install.sh's command-line links would
# be run from a read-only volume. The tarball stays for those, and as
# the build that comes out byte for byte the same; hdiutil writes a
# fresh UUID and the time into every image. The image is signed and
# notarized itself, so Gatekeeper passes it before it is mounted, and
# it holds the app already stapled. Its window, the arrow from the app
# to Applications, is packaging/dmg's background and the layout
# layout.sh made, which finds the background through the volume's
# name: keep it "greycard" here and there.
if [ "$os" = macos ]; then
    dmgroot="target/dist/$name.dmgroot"
    rm -rf "$dmgroot"
    mkdir -p "$dmgroot/.background"
    ditto "$stage/greycard.app" "$dmgroot/greycard.app"
    ln -s /Applications "$dmgroot/Applications"
    cp packaging/dmg/background.tiff "$dmgroot/.background/background.tiff"
    cp packaging/dmg/DS_Store "$dmgroot/.DS_Store"
    tried hdiutil create -ov -volname greycard -srcfolder "$dmgroot" \
        -fs HFS+ -format UDZO -imagekey zlib-level=9 \
        "target/dist/$name.dmg"
    rm -rf "$dmgroot"
    if [ -n "${MACOS_SIGN_IDENTITY:-}" ]; then
        tried codesign --force --timestamp --sign "$MACOS_SIGN_IDENTITY" \
            "target/dist/$name.dmg"
    fi
    if [ -n "${MACOS_NOTARY_PROFILE:-}" ]; then
        notarize "target/dist/$name.dmg"
        staple "target/dist/$name.dmg"
        spctl --assess --type open --context context:primary-signature \
            --verbose=2 "target/dist/$name.dmg"
    fi
    echo "target/dist/$name.dmg"
fi
