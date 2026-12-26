# hm shell hook for bash. In ~/.bashrc, or on macOS ~/.bash_profile:
#   eval "$(hm --init bash)"
#
# The menu draws on /dev/tty and the decision comes back on fd 3: a line with
# the action and the step it is for, then the command. How the command ended
# goes back with `hm --exit`, which may answer with another one. See
# docs/design.md, Shell integration. macOS still has bash 3.2, so this keeps
# to what that knows.

# Names this shell's steps. Not exported, so a shell started from this one has
# its own; the number tells it from an older shell with the same process id.
# Loading the hook again keeps it.
_hm_session=${_hm_session:-$$-$(tty)-$RANDOM}
export -n _hm_session
_hm_next= _hm_bang= _hm_comments=

function hm {
  local _hm_out _hm_code _hm_cmd _hm_act _hm_step
  _hm_ask "$@"
  while [[ -n $_hm_out ]]; do
    _hm_act=${_hm_out%%$'\n'*}
    _hm_cmd=${_hm_out#*$'\n'}
    _hm_step=
    [[ $_hm_act != *' '* ]] || _hm_step=${_hm_act#* }

    case ${_hm_act%% *} in
      run)
        _hm_remember "$_hm_cmd"
        command bash -c "$_hm_cmd"
        _hm_ended $?
        ;;
      # With `:5:10` after it that is where the first gap to fill in is.
      shell | prompt | prompt:*)
        _hm_act=${_hm_act%% *}
        _hm_leave "${_hm_act%%:*}" "$_hm_cmd" "$_hm_step" "${_hm_act#"${_hm_act%%:*}"}"
        return $_hm_code
        ;;
      *)
        printf '%s\n' "hm: the shell hook is out of date; open a new shell" >&2
        return 1
        ;;
    esac
  done
  return $_hm_code
}

# Runs the binary and sets _hm_out and _hm_code of the function above.
function _hm_ask {
  # stdout stays the caller's, so `hm -n … | …` works.
  { _hm_out=$(HM_HOOK_FD=3 HM_HOOK_SHELL=bash HM_SESSION=$_hm_session HM_NAMES_FD=5 HM_HOOK_GAPS=1 command hm "$@" 3>&1 1>&4 4>&- 5< <(_hm_names)); } 4>&1
  _hm_code=$?
}

# The aliases and functions here, for what they make of a command. On a file
# descriptor, as an alias can have a secret in it that nobody else should see
# in the environment.
function _hm_names {
  exec 2>/dev/null
  builtin printf F
  builtin compgen -A function
  if shopt -q expand_aliases; then
    builtin printf '\0A'
    builtin alias -p
  fi
  builtin printf '\0.\0'
}

# Tells hm how a command it handed over ended. After a failure hm may ask what
# to do, and then _hm_out is the next command.
function _hm_ended {
  _hm_out=
  [[ -z $_hm_step ]] || _hm_ask --exit $1 --step $_hm_step
  _hm_code=$1
}

# In the history as if typed, so the up arrow finds it. `history -s` takes the
# line that it is in for its own and drops it, which here is the user's `hm …`.
# So that goes in first, and out again if it was not dropped: when that is
# differs between versions.
function _hm_remember {
  [[ -o history ]] || return 0
  local old=$(_hm_newest) new
  if [[ -n $old ]]; then
    history -s -- "$(_hm_text "$old")"
    new=$(_hm_newest)
    [[ $new == "$old" ]] || history -d "$(_hm_number "$new")"
  fi
  history -s -- "$1"
}

# What bash does before its next prompt, outside any function: a file that is
# sourced there can `declare` for the whole session. The status is passed on
# to what PROMPT_COMMAND had in it already.
_hm_hook='_hm_before || eval "$_hm_left"; _hm_after'

# Leaves a command for the next prompt: `shell` runs it there, and `prompt`
# puts it on the line to be edited.
function _hm_leave {
  _hm_next=$1 _hm_left=$2 _hm_left_step=$3 _hm_gap=$4
  # The command is meant as it was shown, so a `!` in it is not history and a
  # `#` starts a comment, whatever the options say.
  if [[ $- == *H* ]]; then
    _hm_bang=on
    set +H
  fi
  if ! shopt -q interactive_comments; then
    _hm_comments=on
    shopt -s interactive_comments
  fi
  [[ ${PROMPT_COMMAND-} == *"$_hm_hook"* ]] ||
    PROMPT_COMMAND=$_hm_hook$'\n'${PROMPT_COMMAND-}
}

function _hm_before {
  _hm_status=$?
  case $_hm_next in
    shell) return 1 ;;
    prompt)
      _hm_next=entered
      _hm_last=$(_hm_newest)
      _hm_fill "$_hm_left" "${_hm_gap##*:}"
      ;;
    entered)
      # The line was entered and has ended, or was given up and is not in the
      # history: what is in it is what counts, and not what was left there.
      local line=$(_hm_newest)
      if [[ $line == "$_hm_last" ]]; then
        _hm_done
        return 0
      fi
      local ran=$(_hm_text "$line")
      if [[ $_hm_left == *$'\n'* ]]; then
        # Several lines are run one by one, a whole loop counting as one, and
        # older versions come by here after each. In the history a loop is on
        # one line, with `;` in it. If they were changed there is no telling
        # what is still to come, so then it is not known what ran.
        local n=$(($(_hm_number "$line") - $(_hm_number "$_hm_last"))) all
        ran=
        for ((; n > 0; n--)); do
          all=$(_hm_newest $n) line=
          ((n == 1)) || line=$(_hm_newest $((n - 1)))
          ran+=$(_hm_text "${all%"$line"}")
        done
        local want=${_hm_left//[[:space:];]/} got=${ran//[[:space:];]/}
        if [[ $got != "$want" ]]; then
          [[ -n $got && $want == "$got"* ]] || _hm_done
          return 0
        fi
        ran=$_hm_left
      fi
      _hm_report $_hm_status "$ran"
      _hm_done
      ;;
  esac
  return 0
}

function _hm_after {
  local code=$?
  if [[ $_hm_next == shell ]]; then
    _hm_status=$code
    _hm_remember "$_hm_left"
    _hm_report $code "$_hm_left"
    _hm_done
  fi
  return $_hm_status
}

function _hm_report {
  [[ -z $_hm_left_step ]] ||
    HM_RAN=$2 HM_HOOK_SHELL=bash HM_SESSION=$_hm_session HM_NAMES_FD=5 command hm --exit $1 --step $_hm_left_step 5< <(_hm_names)
}

function _hm_done {
  _hm_next=
  [[ -z $_hm_bang ]] || set -H
  [[ -z $_hm_comments ]] || shopt -u interactive_comments
  _hm_bang= _hm_comments=
  _hm_bind ''
  PROMPT_COMMAND=${PROMPT_COMMAND/"$_hm_hook"$'\n'/}
}

# The last line of the history, or the last few: `  501  ls`, or `  501* ls` if
# it was changed.
function _hm_newest {
  HISTTIMEFORMAT=
  history ${1:-1}
}

function _hm_number {
  local n=${1#"${1%%[! ]*}"}
  printf %s "${n%%[!0-9]*}"
}

function _hm_text {
  local line=${1#"${1%%[! ]*}"}
  printf %s "${line#*[ \*] }"
}

# bash cannot be given a line to edit, but a key can stand for one. This one
# is what a terminal sends when it is asked whether it is well, and hm asks as
# soon as the prompt is up.
function _hm_fill {
  if [[ ${TERM-dumb} == dumb || ! ( -o emacs || -o vi ) ]]; then
    _hm_remember "$1"
    printf '%s\n' "hm: the command is the last one in your history" >&2
    return
  fi
  local keys= c i
  for ((i = 0; i < ${#1}; i++)); do
    c=${1:i:1}
    case $c in
      '\' | '"') keys+="\\$c" ;;
      # Ctrl-V, or a line break would enter the line.
      [[:cntrl:]])
        printf -v c '\\C-v\\%03o' "'$c"
        keys+=$c
        ;;
      *) keys+=$c ;;
    esac
  done
  # Back to the end of the gap, if it is where hm says: in a locale without
  # UTF-8 it may be elsewhere.
  if [[ -n $2 && ${1:$2-1:1} == '>' ]]; then
    for ((i = ${#1}; i > $2; i--)); do keys+='\C-^\C-b'; done
  fi
  _hm_bind "$keys"
  (command hm --nudge </dev/null >/dev/null 2>&1 &)
}

function _hm_bind {
  [[ -o emacs || -o vi ]] || return 0
  bind -m emacs "\"\\e[0n\": \"$1\""
  bind -m vi-insert "\"\\e[0n\": \"$1\""
  # The left arrow, whatever that is bound to. Without an Escape, which older
  # versions take for the key in vi mode when it comes from here.
  bind -m emacs '"\C-^\C-b": backward-char'
  bind -m vi-insert '"\C-^\C-b": backward-char'
}
