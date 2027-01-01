#!/usr/bin/env bash
# Local, offline acceptance and packaging. All paths are host paths.
set -euo pipefail
export LC_ALL=C.UTF-8 CARGO_TERM_COLOR=never CARGO_INCREMENTAL=0
if [[ $# != 2 ]]; then
    echo "Usage: bash tools/build-sheng.sh /path/to/images /new/output-directory" >&2
    exit 2
fi
images=$(realpath -e "$1")
out=$(realpath -m "$2")
stock="$images/recovery.img"
cd "$(dirname "$0")/.."
root=$PWD
[[ -r "$stock" && -r "$images/super.img" ]] || { echo "Expected recovery.img and super.img in $images" >&2; exit 2; }
[[ ! -e "$out" && "$out/" != "$images/"* ]] || { echo "Use a new directory outside the input package" >&2; exit 2; }
if [[ -e .git ]]; then
    rev=$(git rev-parse HEAD)
    [[ -z "$(git -c core.filemode=false status --porcelain)" ]] || { echo "Commit the intended inputs before packaging" >&2; exit 2; }
else
    rev=$SOURCE_COMMIT
fi
[[ $rev =~ ^[0-9a-f]{40}$ ]] || { echo "Expected the full source commit" >&2; exit 2; }
: "${ANDROID_NDK_HOME:?Set ANDROID_NDK_HOME to NDK r29}"
grep -q 'Pkg.Revision = 29\.0\.14206865' "$ANDROID_NDK_HOME/source.properties"
: "${CARGO_TARGET_DIR:=$root/target}"
export CARGO_TARGET_DIR
CARGO_TARGET_DIR=$(realpath -m "$CARGO_TARGET_DIR")
export CARGO_PROFILE_DEV_DEBUG=0
# Keep embedded Rust locations stable across two independent source exports.
export RUSTFLAGS="--remap-path-prefix=$root=/src/skyward --remap-path-prefix=$CARGO_TARGET_DIR=/build/skyward --remap-path-prefix=$HOME/.cargo=/cargo"
export CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-6} RUST_TEST_THREADS=${RUST_TEST_THREADS:-4}
export CARGO_NET_OFFLINE=true
mkdir -p "$out"
mkdir "$out/checks"
logs="$out/checks"
name="skyward-v0.7.0-${rev:0:12}-sheng-OS3.0.306.0.WNXCNXM"
printf '%s\n' "$rev" > "$logs/source-commit.txt"
{
    rustc -Vv
    cargo -V
    cargo clippy -V
    cargo ndk --version
    cat "$ANDROID_NDK_HOME/source.properties"
    python3 --version
    lz4 --version
    sha256sum Cargo.lock devices/sheng.toml
} > "$logs/toolchain.txt" 2>&1
run() {
    local label=$1
    shift
    echo "[$label] $*"
    "$@" > "$logs/$label.log" 2>&1 || { tail -80 "$logs/$label.log" >&2; return 1; }
    tail -1 "$logs/$label.log"
}
ndk=(cargo ndk -t arm64-v8a --platform 30)
if [[ ${REBUILD_ONLY:-0} != 1 ]]; then
    run hardware cargo run --locked -p skyward-sheng-check -- "$images"
    run host-check cargo check --locked --workspace --all-targets
    run host-tests cargo test --locked --workspace --no-fail-fast
    python3 - "$logs/host-tests.log" <<'PY'
from pathlib import Path
import sys, re
text = Path(sys.argv[1]).read_text()
suites = re.findall(r'test result: ok\. (\d+) passed; (\d+) failed; (\d+) ignored;', text)
counts = [sum(map(int, group)) for group in zip(*suites)]
required = [
    "logical_reads_cross_zero_and_discontiguous_extents_without_expanding_super",
    "sheng_uses_the_tablets_controller_in_native_landscape",
    "remoteproc_replaces_only_the_legacy_loader_and_keeps_stock_init",
    "tablet_resize_notifies_a_live_pty_once_and_keeps_its_contents",
    "tablet_classic_sidebar_preserves_order_and_shows_every_icon_on_sheng",
    "tablet_fixed_search_stays_visible_and_tappable_over_scrolled_rows",
    "tablet_notices_remain_actionable_and_keys_reach_the_last_section",
    "failed_release_stays_blocked_across_rescue_packages",
    "binary_xattrs_with_line_breaks_and_legacy_values_survive_a_real_archive",
]
missing = [name for name in required if f"{name} ... ok" not in text]
if missing:
    raise SystemExit("Missing required tests: " + ", ".join(missing))
if not counts or not counts[0] or counts[1:] != [0, 0]:
    raise SystemExit("Incomplete test run: " + str(counts))
print(f"{counts[0]} host tests passed")
PY
    run host-clippy cargo clippy --locked --workspace --all-targets -- -D warnings
    run android-check "${ndk[@]}" check --locked --workspace --all-targets
    run android-clippy "${ndk[@]}" clippy --locked --workspace --all-targets -- -D warnings
    run namespace-build cargo build --locked -p skyward-block --example namespace_probe
    for mode in "" --old-private --park-before --park-after; do
        unshare --user --map-root-user "$CARGO_TARGET_DIR/debug/examples/namespace_probe" "$mode"
    done | tee "$logs/namespace.log"
fi
run arm64 "${ndk[@]}" build --locked --release -p skyward -p skyward-icu
run system-init env RUSTFLAGS="$RUSTFLAGS -C target-feature=+crt-static" "${ndk[@]}" build --locked --release -p skyward-system-init --target-dir "$CARGO_TARGET_DIR/system-init"
run host-tools cargo build --locked --release -p skyward-pack -p skyward-preview
android="$CARGO_TARGET_DIR/aarch64-linux-android/release"
init="$CARGO_TARGET_DIR/system-init/aarch64-linux-android/release/system-init"
pack="$CARGO_TARGET_DIR/release/skyward-pack"
args=(recovery --stock "$stock" --binary "$android/skyward" --system-init "$init" --icu "$android/libicu.so"
      --font resources/fonts/MiSansVF.ttf --mono resources/fonts/KirkMono-Regular.ttf --mono-license resources/fonts/KirkMono-OFL.txt)
if [[ ${REBUILD_ONLY:-0} != 1 ]]; then
    # A bad digest must fail before any output appears. Only the temporary
    # copy of the configuration is changed, never the supplied image.
    sed -E 's/^recovery = "[a-f0-9]{64}"/recovery = "0000000000000000000000000000000000000000000000000000000000000000"/' devices/sheng.toml > "$logs/wrong-stock.toml"
    if "$pack" "${args[@]}" --config "$logs/wrong-stock.toml" --out "$logs/rejected.img" > "$logs/rejected-stock.log" 2>&1; then
        echo "Invalid stock digest unexpectedly accepted" >&2
        exit 1
    fi
    grep -q 'stock recovery SHA-256 .* does not match' "$logs/rejected-stock.log"
    [[ ! -e "$logs/rejected.img" ]]
    for group in 'landscape sheng 3048x2032@400' 'portrait sheng 2032x3048@400' 'phone ishtar 1440x3200@560'; do
        read -r label device panel <<< "$group"
        run "preview-$label" "$CARGO_TARGET_DIR/release/skyward-preview" "$logs/$label" --config "devices/$device.toml" --tablet "$panel" --lang zh-CN
        expected=18
        split=true
        if [[ $label == phone ]]; then expected=9; split=false; fi
        grep -q "preview $device $panel split=$split" "$logs/preview-$label.log"
        [[ $(find "$logs/$label" -name '*.png' | wc -l) == "$expected" ]]
    done
fi
run pack "$pack" "${args[@]}" --config devices/sheng.toml --out "$out/$name.img"
"$pack" list "$stock" > "$logs/stock.list"
"$pack" list "$out/$name.img" > "$logs/candidate.list"
"$pack" cat "$out/$name.img" init.recovery.qcom.rc > "$logs/init.recovery.qcom.rc"
python3 - "$out/$name.img" <<'PY'
import sys, zipfile
from pathlib import Path
p = Path(sys.argv[1])
entry = zipfile.ZipInfo(p.name, (1980, 1, 1, 0, 0, 0))
entry.create_system = 3
entry.external_attr = 0o100644 << 16
with zipfile.ZipFile(p.with_suffix(".zip"), "x") as archive:
    archive.writestr(entry, p.read_bytes(), compress_type=zipfile.ZIP_DEFLATED, compresslevel=9)
PY
python3 tools/verify-sheng.py "$stock" "$out/$name.img" "$CARGO_TARGET_DIR" --zip "$out/$name.zip" > "$logs/verification.json"
(
    cd "$out"
    sha256sum "$name.img" "$name.zip" > SHA256SUMS
    sha256sum --check SHA256SUMS
    cat SHA256SUMS
)
echo "Offline candidate only. No device tests performed."
