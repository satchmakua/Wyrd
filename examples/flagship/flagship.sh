#!/bin/sh
# The flagship demonstration (design §1.5), on the interpreter: a change is rejected
# because it reaches for authority its routine was not handed, revised from the
# diagnostic, admitted on the record, run recorded, replayed offline, and explained.
#
#     cargo build --all && sh examples/flagship/flagship.sh
#
# It works on a copy in a temporary directory, so this directory stays as it is. The
# beats are in beats.txt; README.md says what each one shows. WYRD names the binary to
# use, if not the one this repository built.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
if [ -n "${WYRD:-}" ]; then
    wyrd=$WYRD
elif [ -x "$here/../../target/debug/wyrd" ]; then
    wyrd="$here/../../target/debug/wyrd"
elif [ -x "$here/../../target/debug/wyrd.exe" ]; then
    wyrd="$here/../../target/debug/wyrd.exe"
else
    wyrd=wyrd
fi

work=$(mktemp -d)
cp "$here/forecast.wy" "$here/ticket.md" "$here/patch-1.wy" "$here/patch-2.wy" "$work/"
cp -R "$here/data" "$work/"
cd "$work"

while IFS= read -r line; do
    case "$line" in
        '##'*) printf '\n%s\n' "$line" ;;
        '#'* | '') ;;
        *)
            beat=${line%% *}
            rest=${line#* }
            want=${rest%% *}
            args=${rest#* }
            printf '$ wyrd %s\n' "$args"
            set +e
            # shellcheck disable=SC2086 # the arguments are words, split on purpose
            "$wyrd" $args
            got=$?
            set -e
            if [ "$got" != "$want" ]; then
                echo "beat \`$beat\`: wyrd exited $got, where the demonstration expects $want" >&2
                exit 1
            fi
            ;;
    esac
done <"$here/beats.txt"

printf '\nthe demonstration ran in %s\n' "$work"
