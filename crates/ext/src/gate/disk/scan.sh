# Prelude for the validated, reconstructed disk pipeline only. Bash 3.2+.
shopt -s nullglob
set -o pipefail
incomplete=0
measured=0

# All roots and predicates have already been checked and quoted by Rust.
# Feed one shared pipeline so sort, wc and head apply to the combined rows.
search_roots() {
    local n=$1 root code status=0
    shift
    for root in "${@:1:n}"; do
        # GNU find warns about the order of its options when a terminal is its input.
        find -P "$root" "${@:n+1}" </dev/null
        code=$?
        if ((code == 141)); then
            # head has closed its input. Retain an earlier root's error.
            if ((status)); then return "$status"; fi
            return 141
        fi
        if ((code)); then status=$code; fi
    done
    return "$status"
}

# du [options] -- [paths], without the directories that cannot be read. GNU du
# gives those a row with the size of the bare directory, BSD du gives none.
sizes() {
    local path code status=0
    local -a options=() paths=()
    while [[ $1 != -- ]]; do
        options+=("$1")
        shift
    done
    shift
    for path in "$@"; do
        if [[ -d $path && ! -L $path && ! -r $path ]]; then
            echo 'du: Permission denied' >&2
            status=1
        else
            paths+=("$path")
        fi
    done
    # Without a path du would measure the working directory.
    if ((${#paths[@]} == 0)); then return "$status"; fi
    du "${options[@]}" -- "${paths[@]}"
    code=$?
    # When head has closed its input, retain an earlier error.
    if ((code && !(code == 141 && status))); then status=$code; fi
    return "$status"
}

# Size only actual matches. Preserve spaces, quotes and leading dashes,
# keep argument lists bounded, and never invoke du with an empty list.
measure_matches() {
    local path code status=0
    while IFS= read -r -d '' path; do
        set -- "$@" "$path"
        if (( $# == 32 )); then
            sizes -sh -- "$@"
            code=$?
            if ((code == 141)); then return 141; fi
            if ((code)); then status=$code; fi
            set --
        fi
    done
    if (( $# )); then sizes -sh -- "$@" || status=$?; fi
    return "$status"
}

# nullglob would silently drop an unreadable parent in a mixed scan.
# Check each literal parent once, before expanding its filename patterns.
check_roots() {
    local root status=0
    for root in "$@"; do
        if [[ ! -d $root ]]; then
            echo 'glob: No such file or directory' >&2
            status=1
        elif [[ ! -r $root || ! -x $root ]]; then
            echo 'glob: Permission denied' >&2
            status=1
        fi
    done
    return "$status"
}

# The producer keeps walking accessible siblings. Route stderr separately
# so a diagnostic never becomes a measurement, even with sort, wc or head.
diagnostics() {
    local line denied=0 missing=0 other=0
    while IFS= read -r line; do
        case "$line" in
            *": Permission denied"|*": Operation not permitted") ((denied+=1)) ;;
            *": No such file or directory"|*": Not a directory") ((missing+=1)) ;;
            *) ((other+=1)) ;;
        esac
    done
    if ((denied + missing + other)); then
        printf '[Disk scan omissions: access denied %d, missing %d, other errors %d.]\n' "$denied" "$missing" "$other"
    fi
    return 0
}

# Forward the first real row and stream the rest without storing the scan.
# 80 is an internal "empty" signal. Clean empty searches still succeed.
rows() {
    local line summary=0
    while IFS= read -r line; do
        printf '%s\n' "$line"
        case "$1" in
            du_total) if [[ $line == *$'\t'total && $summary == 0 ]]; then summary=1; continue; fi ;;
            df) [[ $line == Filesystem* ]] && continue ;;
            count_with_summary) [[ $line =~ ^[[:space:]]*[01]$ ]] && continue ;;
            count) [[ $line =~ ^[[:space:]]*0$ ]] && continue ;;
        esac
        cat
        return
    done
    return 80
}

# Only the last stage can report an empty result. Keep failures from every
# earlier pipeline stage, including those hidden by a successful filter.
record() {
    local code
    while (( $# > 1 )); do
        if (( $1 != 0 )); then code=1; fi
        shift
    done
    case "$1" in
        0) measured=1 ;;
        80) ;;
        *) code=1 ;;
    esac
    if [[ $code == 1 ]]; then
        incomplete=1
        return 1
    fi
    return 0
}
