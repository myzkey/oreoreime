#!/bin/sh
# Fixed protocol faults for EngineTransportTests; no user data or network access.
# A request is one line of JSON without spaces, as the app writes it. The
# readings of the tests hold nothing that JSON would escape.
scenario=$1
state=$2
[ -e "$state" ] && first=false || first=true
printf started > "$state"

reading() { value=${1#*\"reading\":\"}; printf %s "${value%%\"*}"; }
identity() { value=${1#*\"id\":}; printf %s "${value%%[,\}]*}"; }
# COUNT times the letter x.
letters() { head -c "$1" /dev/zero | tr '\0' x; }

case $scenario in cancellable | ignores-cancel)
  # One line at a time: a request waits until it is given up, `はやい` does not.
  # What arrives is written down, and the process keeps one identity throughout.
  log=${state%/*}/log
  echo start >> "$log"
  while IFS= read -r line; do
    case $line in *'"cancel":'*) echo 'late cancel' >> "$log"; continue ;; esac
    asked=$(reading "$line") id=$(identity "$line")
    echo "$asked" >> "$log"
    answer="{\"id\":$id,\"surfaces\":[\"${asked}候補\"]}"
    if [ "$asked" != はやい ]; then
      IFS= read -r given_up
      [ "$given_up" = "{\"cancel\":$id}" ] || { echo "not a cancel: $given_up" >> "$log"; exit 1; }
      echo cancelled >> "$log"
      [ "$scenario" = cancellable ] && answer="{\"id\":$id,\"surfaces\":[],\"cancelled\":true}"
    fi
    # An answer to an earlier request must be passed over.
    printf '%s\n' 'OREOREIME:{"id":0,"surfaces":["stale"]}'
    printf 'OREOREIME:%s\n' "$answer"
  done
  exit ;;
esac

while IFS= read -r line; do
  payload="OREOREIME:{\"surfaces\":[\"$(reading "$line")候補\"]}"
  if $first; then
    case $scenario in
      crash) exit 7 ;;
      partial-eof) printf 'OREOREIME:{"sur'; exit 0 ;;
      malformed) printf '%s\n' 'OREOREIME:{not-json}'; continue ;;
      empty-surface) printf '%s\n' 'OREOREIME:{"surfaces":[""]}'; continue ;;
      wrong-type) printf '%s\n' 'OREOREIME:{"surfaces":42}'; continue ;;
      too-many)
        list=$(letters 101 | sed 's/x/"x",/g')
        printf 'OREOREIME:{"surfaces":[%s]}\n' "${list%,}"
        continue ;;
      oversized) letters $((65 * 65536)); continue ;;
      # In place of this shell, so that nothing is left when the app ends it.
      timeout) exec sleep 3 ;;
      slow-drip)
        for _ in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30; do
          printf x; sleep 0.04
        done
        continue ;;
    esac
  fi
  case $scenario in
    echo)
      # The request itself as the text of an answer, once for each that is asked for.
      text=\"$(printf %s "$line" | sed 's/["\\]/\\&/g')\"
      case $line in
        *'"among":'*) printf 'OREOREIME:{"surfaces":[%s,%s],"costs":[0,0]}\n' "$text" "$text" ;;
        *) printf 'OREOREIME:{"surfaces":[%s],"costs":[0]}\n' "$text" ;;
      esac ;;
    phrases)
      printf 'OREOREIME:{"surfaces":["今日は雨","京は雨","教派雨","きょうはあめ","今日は飴"],"phrases":%s}\n' \
        '[[[4,"今日は"],[2,"雨"]],[[9,"京は"],[2,"雨"]],[[4,"違う"],[2,"雨"]],null,[[-1,"今日は"],[7,"飴"]]]' ;;
    fragmented-debug)
      printf 'fixed upstream debug'; sleep 0.01
      printf ' line\nOREO'; sleep 0.01
      printf '%s\n' "${payload#OREO}" ;;
    coalesced-debug) printf 'first fixed debug line\nsecond fixed debug line\n%s\n' "$payload" ;;
    large-debug-line) letters $((32 * 65536)); printf '\n%s\n' "$payload" ;;
    fragmented)
      printf OREO; sleep 0.01
      printf 'REIME:{"s'; sleep 0.01
      rest=${payload#'OREOREIME:{"s'}
      printf %s "${rest%?}"; sleep 0.01
      printf '%s\n' "}" ;;
    environment)
      # What the worker was given: its variables, its folder and whether the
      # descriptor $3 of the app reached it.
      [ -e "/dev/fd/$3" ] && descriptor=open || descriptor=closed
      printf 'OREOREIME:{"surfaces":["%s","%s","%s"]}\n' "$(env | cut -d= -f1 | sort | tr '\n' ' ')" "$PATH $(pwd)" "$descriptor" ;;
    debug-prefix) printf 'fixed upstream debug line\n%s\n' "$payload" ;;
    *) printf '%s\n' "$payload" ;;
  esac
done
