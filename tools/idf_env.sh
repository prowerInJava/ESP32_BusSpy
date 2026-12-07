#!/usr/bin/env bash

if [[ "${BASH_SOURCE[0]}" == "$0" ]]; then
    echo "Source this file from a BusSpy tool script." >&2
    exit 1
fi

busspy_default_idf_path() {
    if [[ "${OSTYPE:-}" == darwin* ]]; then
        printf '%s\n' "$HOME/Applications/.espressif/v6.1.1/esp-idf"
    else
        printf '%s\n' "$HOME/esp/esp-idf"
    fi
}

: "${IDF_PATH:=$(busspy_default_idf_path)}"
export IDF_PATH

if [[ ! -f "$IDF_PATH/export.sh" ]]; then
    echo "ESP-IDF not found at $IDF_PATH (set IDF_PATH)" >&2
    return 1
fi

idf_full_ver="$(git -C "$IDF_PATH" describe --tags --always 2>/dev/null \
    | sed -n 's/^v\([0-9][0-9]*\.[0-9][0-9]*\.[0-9][0-9]*\).*/\1/p' | head -n1)"
idf_ver="${idf_full_ver%.*}"
if [[ -z "$idf_full_ver" && -f "$IDF_PATH/tools/cmake/version.cmake" ]]; then
    idf_major="$(sed -n 's/^[[:space:]]*set(IDF_VERSION_MAJOR[[:space:]]\+\([0-9]*\)).*/\1/p' \
        "$IDF_PATH/tools/cmake/version.cmake" | head -n1)"
    idf_minor="$(sed -n 's/^[[:space:]]*set(IDF_VERSION_MINOR[[:space:]]\+\([0-9]*\)).*/\1/p' \
        "$IDF_PATH/tools/cmake/version.cmake" | head -n1)"
    idf_patch="$(sed -n 's/^[[:space:]]*set(IDF_VERSION_PATCH[[:space:]]\+\([0-9]*\)).*/\1/p' \
        "$IDF_PATH/tools/cmake/version.cmake" | head -n1)"
    if [[ -n "$idf_major" && -n "$idf_minor" ]]; then
        idf_ver="$idf_major.$idf_minor"
        idf_full_ver="$idf_ver${idf_patch:+.$idf_patch}"
    fi
fi

if [[ -z "${IDF_TOOLS_PATH:-}" ]]; then
    if [[ -n "$idf_full_ver" ]] &&
       [[ -f "$HOME/.espressif/tools/activate_idf_v${idf_full_ver}.sh" ]] &&
       grep -Fq "IDF_PATH:$IDF_PATH" "$HOME/.espressif/tools/activate_idf_v${idf_full_ver}.sh"; then
        IDF_TOOLS_PATH="$HOME/.espressif/tools"
    else
        IDF_TOOLS_PATH="$HOME/.espressif"
    fi
fi
export IDF_TOOLS_PATH

# EIM's generated activation script knows its non-standard tools and venv
# layout. Use it only when it points at the requested ESP-IDF checkout.
if [[ -n "$idf_full_ver" ]]; then
    eim_activation="$IDF_TOOLS_PATH/activate_idf_v${idf_full_ver}.sh"
    if [[ -f "$eim_activation" ]] && grep -Fq "IDF_PATH:$IDF_PATH" "$eim_activation"; then
        had_nounset=0
        [[ "$-" == *u* ]] && had_nounset=1
        set +u
        # shellcheck disable=SC1090
        . "$eim_activation" >/dev/null
        activation_status=$?
        [[ "$had_nounset" -eq 1 ]] && set -u
        return "$activation_status"
    fi
fi

# Standard ESP-IDF installs keep their Python environments under python_env.
# EIM installs use tools/python/v<version>/venv instead.
if [[ -z "${IDF_PYTHON_ENV_PATH:-}" ]]; then
    candidates=()
    if [[ -n "$idf_ver" ]]; then
        for env in \
            "$IDF_TOOLS_PATH/python/v${idf_full_ver}/venv" \
            "$HOME/.espressif/tools/python/v${idf_full_ver}/venv" \
            "$IDF_TOOLS_PATH/python_env"/idf${idf_ver%.*}_py*_env \
            "$HOME/.espressif/python_env"/idf${idf_ver%.*}_py*_env; do
            [[ -x "$env/bin/python" ]] && candidates+=("$env")
        done
    else
        for env in \
            "$IDF_TOOLS_PATH/python_env"/idf*_env \
            "$HOME/.espressif/python_env"/idf*_env; do
            [[ -x "$env/bin/python" ]] && candidates+=("$env")
        done
    fi

    unique_candidates=()
    for candidate in "${candidates[@]}"; do
        seen=0
        for existing in "${unique_candidates[@]}"; do
            [[ "$candidate" == "$existing" ]] && seen=1
        done
        [[ "$seen" -eq 1 ]] || unique_candidates+=("$candidate")
    done
    if [[ "${#unique_candidates[@]}" -eq 1 ]]; then
        IDF_PYTHON_ENV_PATH="${unique_candidates[0]}"
        export IDF_PYTHON_ENV_PATH
    fi
fi

# shellcheck disable=SC1091
. "$IDF_PATH/export.sh" >/dev/null
