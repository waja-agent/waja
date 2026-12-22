# Private interactive startup. Emit NUL-delimited data, never shell source.
# The subshell keeps the user's options and last exit code intact.
__waja_frame() (
    __status=$?
    builtin set +eux
    builtin set -C
    builtin umask 077
    builtin shopt -s nocasematch
    LC_ALL=C
    __size=0
    {
        while IFS= builtin read -r __n; do
            case "$__n" in
                @IGNORED@|''|*[!a-zA-Z0-9_]*|[0-9]*) continue ;;
            esac
            case "$(builtin declare -p "$__n" 2>/dev/null)" in
                "declare -- "*) __kind=s ;;
                "declare -x "*) __kind=x ;;
                *) continue ;;
            esac
            __v=${!__n}
            (( ${#__v} <= 8192 )) || continue
            (( __size += ${#__v} + ${#__n} + 4 ))
            (( __size < 131000 )) || break
            builtin printf '%s\0%s\0%s\0' "$__kind" "$__n" "$__v"
        done < <(builtin compgen -v)
        builtin printf 'END\0'
    } > @FRAME@.new && /bin/mv -f @FRAME@.new @FRAME@
    builtin exit "$__status"
)
builtin unset PROMPT_COMMAND
PROMPT_COMMAND=__waja_frame
# This file itself runs ahead of the first prompt, which needs its data too.
__waja_frame
