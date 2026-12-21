#!/usr/bin/env bash
# Run with both macOS Bash 3 and a current Bash.
set -eu
bootstrap="$(dirname "$0")/../../app/assets/bundled/bootstrap/bash_body.sh"
prompt_function=$(sed -n '/^    function warp_update_continuation_prompt() {$/,/^    }$/p' "$bootstrap")
eval "$prompt_function"
export WARP_HONOR_PS1

WARP_HONOR_PS1=1
PS2='> '
warp_update_continuation_prompt
[[ "$PS2" == '> ' ]]

WARP_HONOR_PS1=0
warp_update_continuation_prompt
if [[ ${BASH_VERSINFO[0]} == 3 ]]; then
    [[ "$PS2" == '' ]]
else
    [[ "$PS2" == '> ' ]]
fi
WARP_HONOR_PS1=1
warp_update_continuation_prompt
[[ "$PS2" == '> ' ]]

for custom in '' 'continue: '; do
    PS2="$custom"
    WARP_HONOR_PS1=0
    warp_update_continuation_prompt
    [[ "$PS2" == "$custom" ]]
    WARP_HONOR_PS1=1
    warp_update_continuation_prompt
    [[ "$PS2" == "$custom" ]]
done

WARP_HONOR_PS1=0
PS2='> '
warp_update_continuation_prompt
PS2='user changed PS2'
WARP_HONOR_PS1=1
warp_update_continuation_prompt
[[ "$PS2" == 'user changed PS2' ]]
