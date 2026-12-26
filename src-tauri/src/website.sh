# Run in the user's terminal. Keep state outside the watched project tree.
state=$1

open_website() {
    if [[ -x /usr/bin/open ]]; then
        /usr/bin/open "$1" </dev/null >/dev/null 2>&1 &
    elif command -v xdg-open >/dev/null; then
        xdg-open "$1" </dev/null >/dev/null 2>&1 &
    fi
}

url_pattern='https?://(localhost|127[.]0[.]0[.]1|0[.]0[.]0[.]0):[0-9]+'
if [[ -f "$state" ]]; then
    read -r pid url < "$state"
    if [[ "$pid" =~ ^[1-9][0-9]*$ ]] && kill -0 "$pid" 2>/dev/null; then
        if [[ "$url" =~ ^$url_pattern$ ]]; then
            open_website "$url"
        fi
        exit 0
    fi
    rm -f "$state"
fi

# Publish the PID before start.sh can touch a port. exec preserves this PID.
printf '%s\n' "$$" > "$state.$$" || exit 1
ln "$state.$$" "$state" || { rm -f "$state.$$"; exit 1; }
rm -f "$state.$$"
exec bash ./start.sh > >(
    opened=
    while IFS= read -r line || [[ -n "$line" ]]; do
        printf '%s\n' "$line"
        # Vite can color the port separately from the host.
        ansi=$'\033''\[[0-9;]*m'
        while [[ "$line" =~ $ansi ]]; do line=${line/"${BASH_REMATCH[0]}"/}; done
        if [[ -z "$opened" && "$line" =~ $url_pattern ]]; then
            url=${BASH_REMATCH[0]}
            url=${url/0.0.0.0/localhost}
            opened=1
            printf '%s %s\n' "$$" "$url" > "$state.$$"
            mv "$state.$$" "$state"
            open_website "$url"
        fi
    done
) 2>&1
