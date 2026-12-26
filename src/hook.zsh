# hm shell hook for zsh. In ~/.zshrc:  eval "$(hm --init zsh)"
#
# The menu draws on /dev/tty and the decision comes back on fd 3: a line with
# the action and the step it is for, then the command. How the command ended
# goes back with `hm --exit`, which may answer with another one. See
# docs/design.md, Shell integration.

# Names this shell's steps. Not exported, so a shell started from this one has
# its own; the number tells it from an older shell with the same process id.
# Loading the hook again keeps it.
typeset -g +x _hm_session=${_hm_session:-$$-${TTY#/dev/}-$RANDOM}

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
        # In the history as if typed, so the up arrow finds it.
        print -rs -- "$_hm_cmd"
        command ${commands[bash]:-sh} -c "$_hm_cmd"
        _hm_ended $?
        ;;
      shell)
        # cd, export, source: entered at the next prompt rather than evaluated
        # here, where a sourced file's `typeset` would be local to this function.
        _hm_leave "$_hm_cmd" "$_hm_step" accept
        return $_hm_code
        ;;
      # With `:5:10` after it that is where the first gap to fill in is.
      prompt | prompt:*)
        _hm_leave "$_hm_cmd" "$_hm_step" '' "${${_hm_act%% *}#prompt}"
        return $_hm_code
        ;;
      *)
        print -ru2 -- "hm: the shell hook is out of date; open a new shell"
        return 1
        ;;
    esac
  done
  return $_hm_code
}

# Runs the binary and sets _hm_out and _hm_code of the function above.
function _hm_ask {
  # stdout stays the caller's, so `hm -n … | …` works.
  { _hm_out=$(HM_HOOK_FD=3 HM_HOOK_SHELL=zsh HM_SESSION=$_hm_session HM_NAMES_FD=5 HM_HOOK_GAPS=1 command hm "$@" 3>&1 1>&4 4>&- 5< <(_hm_names)) } 4>&1
  _hm_code=$?
}

# The aliases and functions here, for what they make of a command. On a file
# descriptor, as an alias can have a secret in it that nobody else should see
# in the environment.
function _hm_names {
  local k v on=
  [[ ! -o aliases ]] || on=1
  emulate -L zsh
  exec 2>/dev/null
  zmodload zsh/parameter || return
  (( ! ${#functions} )) || builtin print -rN -- f${^${(@k)functions}}
  if [[ -n $on ]]; then
    for k v in "${(@kv)aliases}"; do builtin print -rN -- "a$k=$v"; done
    for k in "${(@k)galiases}"; do builtin print -rN -- "g$k"; done
    for k in "${(@k)saliases}"; do builtin print -rN -- "s$k"; done
  fi
  builtin print -rN -- .
}

# Tells hm how a command it handed over ended. After a failure hm may ask what
# to do, and then _hm_out is the next command.
function _hm_ended {
  _hm_out=
  [[ -z $_hm_step ]] || _hm_ask --exit $1 --step $_hm_step
  _hm_code=$1
}

# Leaves a command at the next prompt; with `accept`, enters it there too.
function _hm_leave {
  print -rz -- "$1"
  typeset -g _hm_left=$2 _hm_accept=$3 _hm_gap=$4 _hm_banghist= _hm_comments=
  # The command is meant as it was shown, so a `!` in it is not history. zsh
  # looks at the option before the line editor starts, so it goes off now and
  # comes back once the line is up.
  if [[ -o banghist ]]; then
    _hm_banghist=on
    unsetopt banghist
  fi
  # And a `#` starts a comment, which it does not at a prompt by default:
  # `cd x # a; b` would run b. This one is read when the line is entered, so
  # it stays until then.
  if [[ ! -o interactivecomments ]]; then
    _hm_comments=on
    setopt interactivecomments
  fi
  autoload -Uz add-zle-hook-widget add-zsh-hook
  add-zle-hook-widget line-init _hm_line_init
}

function _hm_line_init {
  add-zle-hook-widget -d line-init _hm_line_init
  [[ -z $_hm_banghist ]] || setopt banghist
  typeset -g _hm_ran= _hm_ran_step=
  add-zsh-hook preexec _hm_entered
  add-zsh-hook precmd _hm_done
  [[ -z $_hm_accept || -z $BUFFER ]] || zle .accept-line
  [[ -z $_hm_gap ]] || _hm_to_gap ${(s.:.)_hm_gap}
}

# Selects a gap: the cursor is after it, and what is typed takes its place.
function _hm_to_gap {
  emulate -L zsh
  # In a locale without UTF-8 it may be elsewhere.
  [[ $BUFFER[$1+1] == '<' && $BUFFER[$2] == '>' ]] || return 0
  typeset -ga _hm_parts=("$BUFFER[1,$1]" "$BUFFER[$1+1,$2]" "$BUFFER[$2+1,-1]")
  MARK=$1 CURSOR=$2 REGION_ACTIVE=1
  add-zle-hook-widget line-pre-redraw _hm_in_gap
}

# After each key, until one has done something. zsh inserts next to what is
# selected and not in place of it, so the gap is taken out here.
function _hm_in_gap {
  emulate -L zsh
  local before=$_hm_parts[1] gap=$_hm_parts[2] after=$_hm_parts[3] new
  local -i from=$#before to=$(($#before + $#gap))
  [[ $BUFFER != "$before$gap$after" || $CURSOR != $to ]] || return 0
  add-zle-hook-widget -d line-pre-redraw _hm_in_gap
  REGION_ACTIVE=0
  if [[ $BUFFER == "$before$gap"?*"$after" && $CURSOR == $(($#BUFFER - $#after)) ]]; then
    new=$BUFFER[$to+1,$CURSOR]
  elif [[ $BUFFER != "$before${gap%?}$after" ]]; then
    return 0
  fi
  BUFFER=$before$new$after
  CURSOR=$(($from + $#new))
}

# The line has been read and is about to run: what is in it is what counts,
# and not what was left there.
function _hm_entered {
  _hm_comments_off
  _hm_ran=${1:-$3} _hm_ran_step=$_hm_left
}

# It has ended, or the line was given up and nothing ran.
function _hm_done {
  local code=$?
  add-zsh-hook -d preexec _hm_entered
  add-zsh-hook -d precmd _hm_done
  _hm_comments_off
  [[ -z $_hm_ran || -z $_hm_ran_step ]] ||
    HM_RAN=$_hm_ran HM_HOOK_SHELL=zsh HM_SESSION=$_hm_session HM_NAMES_FD=5 command hm --exit $code --step $_hm_ran_step 5< <(_hm_names)
}

function _hm_comments_off {
  [[ -z $_hm_comments ]] || unsetopt interactivecomments
  _hm_comments=
}

# A request is words, not patterns: `hm what is *.log` should not glob.
alias hm='noglob hm'
