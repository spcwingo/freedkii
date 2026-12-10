#!/bin/sh
# Run the retail DKII.exe under Wine far enough to reach its front end.
#
# Two environment-side workarounds are applied; both are described in
# docs/reversing-dkii-exe.md under "Running the retail executable":
#
#   1. Wine refuses the game's relative RegOpenKeyExA(..., samDesired = 0)
#      calls, so a *copy* of the executable gets the one-byte change at file
#      offset 0x1AF5BE (push 0 -> push 0x19). The retail file is never touched.
#   2. The per-group settings the game reads by name are written into the
#      prefix's registry (only when Configuration\Video is still empty).
#
# The game is started inside a Wine virtual desktop. Its front end asks for
# 800x600x16 exclusive fullscreen and grabs the display; under Wine that can
# take over (and on one machine hard-lock) the X session. Inside a virtual
# desktop the mode change is emulated within an ordinary X window instead.
#
# The game directory defaults to the parent of this repository; set DK2_DIR to
# override it, WINEPREFIX to use a different prefix, and DK2_DESKTOP to change
# (or empty it to disable) the virtual desktop, e.g. DK2_DESKTOP='dk2,800x600'.
set -eu

usage() {
	printf 'usage: %s [game arguments...]\n' "${0##*/}" >&2
	printf '  DK2_DIR    install directory holding DKII.exe (default: repo parent)\n' >&2
	printf '  WINEPREFIX Wine prefix (default: %s)\n' "$HOME/.wine-dk2clean" >&2
	printf '  DK2_DESKTOP Wine virtual desktop (default: dk2,1024x768; empty to disable)\n' >&2
	printf '  defaults to no arguments but -NOMOVIES\n' >&2
	exit 2
}

case ${1:-} in
	-h|--help) usage ;;
esac

script_dir=$(cd -- "$(dirname -- "$0")" && pwd)
repo_dir=$(dirname -- "$script_dir")
game_dir=${DK2_DIR:-$(dirname -- "$repo_dir")}
retail=$game_dir/DKII.exe
patched=$game_dir/DKII_test.exe
patch_offset=0x1AF5BE
video_key='HKCU\software\Bullfrog Productions Ltd\Dungeon Keeper II\Configuration\Video'

[ -f "$retail" ] || {
	printf '%s: no retail DKII.exe (set DK2_DIR)\n' "${0##*/}" >&2
	exit 1
}

WINEPREFIX=${WINEPREFIX:-$HOME/.wine-dk2clean}
export WINEPREFIX
DK2_DESKTOP=${DK2_DESKTOP-dk2,1024x768}

# The patch site is `push 0` / `push 0` in RegOpenKeyExA's argument setup; only
# the first of the pair is changed. Refuse anything that does not look like it.
bytes=$(od -An -tx1 -j $((patch_offset - 1)) -N 2 "$retail" | tr -d ' \n')
case $bytes in
6a00) ;;
*)
	printf '%s: unexpected bytes %s at %s in DKII.exe, not patching\n' \
		"${0##*/}" "$bytes" "$patch_offset" >&2
	exit 1
	;;
esac

if [ ! -f "$patched" ] || [ "$retail" -nt "$patched" ]; then
	cp -- "$retail" "$patched"
	printf '\031' | dd of="$patched" bs=1 seek=$((patch_offset)) \
		conv=notrunc status=none
	printf 'wrote %s (one byte changed at %s)\n' "$patched" "$patch_offset" >&2
fi

if ! wine reg query "$video_key" /v 'Screen Width' >/dev/null 2>&1; then
	printf 'populating %s\n' "$video_key" >&2
	for entry in 'Screen Width:640' 'Screen Height:480' 'Screen Depth:16' \
		'Screen Windowed:0' 'Screen Hardware3D:1' 'Screen Swap:0' \
		'Screen Mode Type:0'; do
		wine reg add "$video_key" /v "${entry%%:*}" /t REG_DWORD \
			/d "${entry##*:}" /f >/dev/null
	done
fi

if [ $# -eq 0 ]; then
	set -- -NOMOVIES
fi

if [ -n "$DK2_DESKTOP" ]; then
	# explorer.exe receives a plain argument list, so hand it a Windows path.
	win_path=$(winepath -w "$patched")
	printf 'running %s %s in virtual desktop %s\n' "$win_path" "$*" "$DK2_DESKTOP" >&2
	exec wine explorer /desktop="$DK2_DESKTOP" "$win_path" "$@"
fi

printf 'running %s %s\n' "$patched" "$*" >&2
exec wine "$patched" "$@"
