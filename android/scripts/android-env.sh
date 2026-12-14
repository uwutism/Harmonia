#!/usr/bin/env sh
# Discovers ANDROID_HOME, ANDROID_SDK_ROOT, ANDROID_NDK_HOME, ANDROID_JAR, and JDK 17-20
# without hardcoding user-specific paths, then executes any provided command.

SCRIPT_DIR="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
ANDROID_ROOT="$(dirname -- "$SCRIPT_DIR")"

read_local_prop() {
    key="$1"
    props="$ANDROID_ROOT/local.properties"
    [ -f "$props" ] || return 1
    awk -F= -v k="$key" '$1 ~ "^[[:space:]]*"k"[[:space:]]*$" { sub(/^[[:space:]]+/, "", $2); print $2; exit }' "$props"
}

if [ -z "${ANDROID_HOME:-}" ] || [ ! -d "${ANDROID_HOME:-}" ]; then
    for cand in "${ANDROID_SDK_ROOT:-}" "$(read_local_prop sdk.dir || true)" "$HOME/Android/Sdk" "$HOME/Library/Android/sdk"; do
        if [ -n "$cand" ] && [ -d "$cand" ]; then
            ANDROID_HOME="$cand"
            break
        fi
    done
fi
export ANDROID_HOME
export ANDROID_SDK_ROOT="${ANDROID_SDK_ROOT:-$ANDROID_HOME}"

if [ -z "${ANDROID_NDK_HOME:-}" ] || [ ! -f "${ANDROID_NDK_HOME:-}/source.properties" ]; then
    for cand in "${ANDROID_NDK_ROOT:-}" "$(read_local_prop ndk.dir || true)"; do
        if [ -n "$cand" ] && [ -f "$cand/source.properties" ]; then
            ANDROID_NDK_HOME="$cand"
            break
        fi
    done
    if [ -z "${ANDROID_NDK_HOME:-}" ] && [ -d "$ANDROID_HOME/ndk" ]; then
        ANDROID_NDK_HOME="$(ls -1d "$ANDROID_HOME"/ndk/* 2>/dev/null | sort -r | head -n1 || true)"
    fi
fi
export ANDROID_NDK_HOME

if [ -z "${ANDROID_JAR:-}" ] || [ ! -f "${ANDROID_JAR:-}" ]; then
    if [ -f "$ANDROID_HOME/platforms/android-34/android.jar" ]; then
        ANDROID_JAR="$ANDROID_HOME/platforms/android-34/android.jar"
    elif [ -d "$ANDROID_HOME/platforms" ]; then
        ANDROID_JAR="$(ls -1 "$ANDROID_HOME"/platforms/android-*/android.jar 2>/dev/null | sort -r | head -n1 || true)"
    fi
fi
export ANDROID_JAR

if [ -z "${JAVA_HOME:-}" ] || [ ! -x "${JAVA_HOME:-}/bin/javac" ]; then
    for root in "$HOME/tools" "$HOME/.jdks" /usr/lib/jvm /Library/Java/JavaVirtualMachines; do
        [ -d "$root" ] || continue
        for cand in "$root"/jdk-17* "$root"/java-17* "$root"/*/Contents/Home; do
            if [ -x "$cand/bin/javac" ]; then
                JAVA_HOME="$cand"
                break 2
            fi
        done
    done
fi
export JAVA_HOME

if [ "$#" -gt 0 ]; then
    exec "$@"
fi
