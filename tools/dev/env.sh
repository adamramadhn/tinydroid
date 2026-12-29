# source me: where things are on this computer. Everything can be set from outside; the scripts in java/, tests/ and tools/ look at the same names.
R=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
export TOOLS=${TOOLS:-$HOME/tinydroid-tools}      # tools/dev/setup.sh fills it: android-15 (build-tools), android-11 (platform 30), platform-tools, fwstubs.jar
export SYS=${SYS:-$R/image}                 # the system image
WSYS=${WSYS:-$R/image-win}                  # the same without symbolic links, for the Windows program (tools/dev/winimage.sh)
BIN=${BIN:-$R/target/quick/tinydroid}
EXE=${EXE:-$R/target/x86_64-pc-windows-gnu/quick/tinydroid.exe}
WINE=${WINE:-wine}; export WINEPREFIX=${WINEPREFIX:-$TOOLS/wine} WINEDEBUG=${WINEDEBUG:--all} WINEARCH=win64
export LC_ALL=C.UTF-8
# macOS: Java and debugfs of Homebrew are not in the path by themselves, and /usr/bin/java is only a door to one that may not be there
if [ "$(uname)" = Darwin ]; then
    for d in "$(brew --prefix 2> /dev/null || echo /opt/homebrew)"/opt/{openjdk@17/bin,e2fsprogs/sbin}; do [ ! -d "$d" ] || PATH=$d:$PATH; done; export PATH
fi
# a file into a folder, in place of the one with its name: whoever has the old one mapped keeps it
into() { rm -f "$2/$(basename "$1")"; cp "$1" "$2/"; }
# paths of this computer as the Windows program wants them (what --open names is one of the device)
wpath() { local x o; a=(); for x in "$@"; do case "$o$x" in /*) a+=("Z:${x//\//\\}");; *) a+=("$x");; esac; o=; [ "$x" != --open ] || o=$x; done; }
