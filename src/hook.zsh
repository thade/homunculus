# hm shell hook for zsh. In ~/.zshrc:  eval "$(hm --init zsh)"
#
# The menu draws on /dev/tty and the decision comes back on fd 3: a line with
# the action, then the command. See docs/design.md, Shell integration.

function hm {
  local _hm_out _hm_code
  # stdout stays the caller's, so `hm -n … | …` works.
  { _hm_out=$(HM_HOOK_FD=3 command hm "$@" 3>&1 1>&4 4>&-) } 4>&1
  _hm_code=$?
  [[ -n $_hm_out ]] || return $_hm_code
  local _hm_cmd=${_hm_out#*$'\n'}

  case ${_hm_out%%$'\n'*} in
    run)
      # In the history as if typed, so the up arrow finds it.
      print -rs -- "$_hm_cmd"
      command ${commands[bash]:-sh} -c "$_hm_cmd"
      ;;
    shell)
      # cd, export, source: entered at the next prompt rather than evaluated
      # here, where a sourced file's `typeset` would be local to this function.
      _hm_leave "$_hm_cmd" accept
      ;;
    prompt)
      _hm_leave "$_hm_cmd"
      ;;
    *)
      print -ru2 -- "hm: the shell hook is out of date; open a new shell"
      return 1
      ;;
  esac
}

# Leaves a command at the next prompt; with `accept`, enters it there too.
function _hm_leave {
  print -rz -- "$1"
  typeset -g _hm_accept=$2 _hm_banghist= _hm_comments=
  # The command is meant as it was shown, so a `!` in it is not history. zsh
  # looks at the option before the line editor starts, so it goes off now and
  # comes back once the line is up.
  if [[ -o banghist ]]; then
    _hm_banghist=on
    unsetopt banghist
  fi
  # And a `#` starts a comment, which it does not at a prompt by default:
  # `cd x # a; b` would run b. This one is read when the line is entered, so
  # it stays until the prompt after.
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
  [[ -z $_hm_comments ]] || add-zsh-hook precmd _hm_comments_off
  [[ -z $_hm_accept || -z $BUFFER ]] || zle .accept-line
}

function _hm_comments_off {
  add-zsh-hook -d precmd _hm_comments_off
  unsetopt interactivecomments
}

# A request is words, not patterns: `hm what is *.log` should not glob.
alias hm='noglob hm'
