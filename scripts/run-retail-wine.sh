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
# Set DK2_HEADLESS=1 to run on a private headless Weston display instead of
# the caller's X session. The script starts weston's headless backend with
# Xwayland, exports that display, and kills weston when the game exits, so the
# game cannot grab the pointer, change the caller's mode or show a window on
# the real desktop. Xwayland only offers a 24-bit root, and the game asks for
# 16 bpp, so headless mode always uses a Wine virtual desktop (which supplies
# its own 640x480x16 screen). Use `import -display <display>` or x11grab on
# that display to capture frames.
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
	printf '  DK2_HEADLESS=1 run on a private headless Weston/Xwayland display\n' >&2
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
desktop_was_set=${DK2_DESKTOP+x}
DK2_DESKTOP=${DK2_DESKTOP-dk2,1024x768}

# A private display keeps the game off the caller's desktop entirely. The
# virtual desktop is mandatory here: Xwayland's root is 24 bpp and the game
# asks for 16 bpp, which Wine's virtual desktop provides.
headless_dir=
weston_pid=
cleanup_headless() {
	if [ -n "$weston_pid" ]; then
		kill "$weston_pid" 2>/dev/null || true
		wait "$weston_pid" 2>/dev/null || true
	fi
	if [ -n "$headless_dir" ]; then
		rm -rf -- "$headless_dir"
	fi
}
if [ "${DK2_HEADLESS:-0}" = 1 ]; then
	command -v weston >/dev/null 2>&1 || {
		printf '%s: DK2_HEADLESS needs weston\n' "${0##*/}" >&2
		exit 1
	}
	# A 640x480 desktop shows the whole game inside the private 640x480
	# Xwayland root; the real-desktop default of 1024x768 would clip it.
	[ -n "$desktop_was_set" ] || DK2_DESKTOP=dk2,640x480
	[ -n "$DK2_DESKTOP" ] || {
		printf '%s: DK2_HEADLESS cannot disable the virtual desktop (the game needs a 16 bpp screen)\n' "${0##*/}" >&2
		exit 1
	}
	headless_dir=$(mktemp -d)
	chmod 700 "$headless_dir"
	trap cleanup_headless EXIT INT TERM
	XDG_RUNTIME_DIR=$headless_dir weston --backend=headless-backend.so \
		--socket=dk2-headless --width=640 --height=480 --xwayland \
		--idle-time=0 >"$headless_dir/weston.log" 2>&1 &
	weston_pid=$!
	display=
	tries=0
	while [ $tries -lt 100 ]; do
		display=$(sed -n 's/.*xserver listening on display \(:[0-9][0-9]*\).*/\1/p' \
			"$headless_dir/weston.log" 2>/dev/null | tail -n 1)
		if [ -n "$display" ] && [ -S "/tmp/.X11-unix/X${display#:}" ]; then
			break
		fi
		sleep 0.1
		tries=$((tries + 1))
	done
	if [ -z "$display" ]; then
		cat "$headless_dir/weston.log" >&2
		printf '%s: weston did not start an Xwayland display\n' "${0##*/}" >&2
		exit 1
	fi
	DISPLAY=$display
	export DISPLAY
	printf 'headless display %s (weston pid %s)\n' "$DISPLAY" "$weston_pid" >&2
fi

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

status=0
if [ -n "$DK2_DESKTOP" ]; then
	# explorer.exe receives a plain argument list, so hand it a Windows path.
	win_path=$(winepath -w "$patched")
	printf 'running %s %s in virtual desktop %s\n' "$win_path" "$*" "$DK2_DESKTOP" >&2
	wine explorer /desktop="$DK2_DESKTOP" "$win_path" "$@" || status=$?
else
	printf 'running %s %s\n' "$patched" "$*" >&2
	wine "$patched" "$@" || status=$?
fi
exit "$status"
