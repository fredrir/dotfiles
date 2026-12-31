mux() {
  local mux_socket="$HOME/.local/share/dot-term/localmux.sock"
  WEZTERM_UNIX_SOCKET="$mux_socket" dot-term cli --prefer-mux --no-auto-start "$@"
}

# TODO: Disallow connection when already connected
attach_mux() {
  emulate -L zsh

  if [[ $1 == (-l|--list) ]]; then
    mux-route --list $2
    return
  fi

  if [[ -z $WEZTERM_PANE ]]; then
    print -ru2 'attach_mux: not a dot-term pane'
    return 1
  fi
  local target=${1:-peer}
  if [[ $target == *[^[:alnum:]._-]* ]]; then
    print -ru2 "attach_mux: invalid host: $target"
    return 1
  fi

  zmodload zsh/datetime
  local id="$$:$EPOCHREALTIME"
  local tty_state reply
  tty_state=$(stty -g </dev/tty) || return 1
  stty -echo -icanon </dev/tty
  {
    set_user_var ATTACH_MUX "v2:$target:$id"$'\0'"$HOME"$'\0'"$PWD"
    while IFS= read -r -t 60 -d $'\a' reply </dev/tty; do
      [[ $reply == "$id "* ]] || continue
      reply=${reply#"$id "}
      [[ -z $reply ]] && return 0
      print -ru2 -- "$reply"
      return 1
    done
    print -ru2 'attach_mux: no reply from dot-term'
    return 1
  } always {
    stty "$tty_state" </dev/tty
  }
}

[[ $HOST == "macie" ]] && alias archie='attach_mux archie'
[[ $HOST == "archie" ]] && alias macie='attach_mux macie'

alias s="attach_mux"

if [[ -n $WEZTERM_PANE ]]; then
  export WEZTERM_SHELL_SKIP_SEMANTIC_ZONES=1
  export WEZTERM_SHELL_SKIP_CWD=1

  : ${WEZTERM_HOSTNAME:=$HOST}

  if [[ -o interactive && $TERM != (linux|dumb) && ${WEZTERM_SHELL_SKIP_ALL-} != 1 && -z ${WEZTERM_SHELL_SKIP_USER_VARS-} ]]; then
    _dot_term_user_var() {
      _b64 "$2"
      if [[ -z ${TMUX-} ]]; then
        printf -v REPLY '\e]1337;SetUserVar=%s=%s\a' "$1" "$REPLY"
      else
        printf -v REPLY '\ePtmux;\e\e]1337;SetUserVar=%s=%s\a\e\\' "$1" "$REPLY"
      fi
    }
    () {
      local REPLY name value
      typeset -g _dot_term_prompt_vars=
      for name value in WEZTERM_PROG '' WEZTERM_USER "$USERNAME" WEZTERM_IN_TMUX "${${TMUX:+1}:-0}" WEZTERM_HOST "$WEZTERM_HOSTNAME"; do
        _dot_term_user_var $name "$value"
        _dot_term_prompt_vars+=$REPLY
      done
    }
    __dot_term_user_vars_precmd() {
      local REPLY git=0
      _git_root && git=1
      _dot_term_user_var WEZTERM_GIT "$git"
      print -rn -- "$REPLY"
      _dot_term_user_var WEZTERM_JOBS "${#jobstates}"
      print -rn -- "$REPLY"
      print -rn -- "$_dot_term_prompt_vars"
    }
    __dot_term_user_vars_preexec() {
      local REPLY
      _dot_term_user_var WEZTERM_PROG "$1"
      print -rn -- "$REPLY"
    }
    precmd_functions+=(__dot_term_user_vars_precmd)
    preexec_functions+=(__dot_term_user_vars_preexec)
  fi
fi

if (($+functions[omz_termsupport_cwd])); then
  _omz_urlencode_path() {
    emulate -L zsh -o no_multibyte
    local in=$1 out='' byte
    local -i i
    for ((i = 1; i <= ${#in}; i++)); do
      byte=${in[i]}
      if [[ $byte == [A-Za-z0-9\;/?:@\&=+\$,_.\!\~\*\(\)-] ]]; then
        out+=$byte
      else
        out+=%$(([##16] #byte))
      fi
    done
    REPLY=$out
  }
  omz_termsupport_cwd() {
    setopt localoptions unset
    local REPLY URL_HOST URL_PATH
    if [[ ${langinfo[CODESET]} == (UTF-8|utf8|US-ASCII) ]]; then
      if [[ $_omz_cwd_key != "$HOST/$PWD" ]]; then
        _omz_urlencode_path $HOST
        _omz_cwd_host=$REPLY
        _omz_urlencode_path $PWD
        _omz_cwd_path=$REPLY
        _omz_cwd_key="$HOST/$PWD"
      fi
      URL_HOST=$_omz_cwd_host URL_PATH=$_omz_cwd_path
    else
      URL_HOST="$(omz_urlencode -P $HOST)" || return 1
      URL_PATH="$(omz_urlencode -P $PWD)" || return 1
    fi
    [[ -z "$KONSOLE_PROFILE_NAME" && -z "$KONSOLE_DBUS_SESSION" ]] || URL_HOST=""
    printf "\e]7;file://%s%s\e\\" "${URL_HOST}" "${URL_PATH}"
  }
  chpwd_functions+=(omz_termsupport_cwd)
fi

[[ -o interactive ]] || return 0

if [[ $WEZTERM_PANE_READY == 1 && -n $WEZTERM_PANE ]]; then
  unset WEZTERM_PANE_READY
  autoload -Uz add-zle-hook-widget
  _dot_term_pane_ready() {
    zle -R
    printf '\e]1337;SetUserVar=WEZTERM_PANE_READY=MQ==\a'
    add-zle-hook-widget -d line-init _dot_term_pane_ready
  }
  zle -N _dot_term_pane_ready
  add-zle-hook-widget line-init _dot_term_pane_ready
fi

_dot_term_reset_prompt() {
  (($+functions[_prompt_render_left])) && _prompt_render_left
  (($+functions[omz_termsupport_precmd])) && omz_termsupport_precmd
  (($+functions[__dot_term_user_vars_precmd])) && __dot_term_user_vars_precmd
  zle reset-prompt
}

_dot_term_open_yazi() {
  local yazi_status
  zle -I
  ycd
  yazi_status=$?
  _dot_term_reset_prompt
  return "$yazi_status"
}

zle -N dot-term-open-yazi _dot_term_open_yazi

_dot_term_cd_preview() {
  local REPLY
  if (($+functions[_find_python_project_venv])); then
    _find_python_project_venv
    local -x VIRTUAL_ENV=$REPLY
    [[ -n $VIRTUAL_ENV ]] || unset VIRTUAL_ENV
  fi

  _dot_term_reset_prompt
  zle -R
  return 0
}

_dot_term_cd() {
  local destination=${1:-}
  if [[ -z $destination || ! -d $destination ]]; then
    zle -M "Not an existing directory: ${destination:-<unset>}"
    return 1
  fi

  [[ ${PWD:A} == "${destination:A}" ]] && return 0

  local -a chpwd_functions=(_dot_term_cd_preview "${chpwd_functions[@]}")
  builtin cd -- "$destination" || return
  _dot_term_reset_prompt
}

_dot_term_go_to_dir() {
  local target=$1 name=${1%%/*}
  if [[ $target == /* ]]; then
    REPLY=$target
    return
  fi
  [[ -n $name && $name != *[^[:IDENT:]]* ]] || return 1
  REPLY=${(P)name}${target#"$name"}
}

_dot_term_go_to() {
  local target='' char REPLY
  while read -rs -t 1 -k 1 char && [[ $char != $'\a' ]]; do target+=$char; done

  if ! _dot_term_go_to_dir "$target"; then
    zle -M "Invalid target: $target"
    return 1
  fi
  _dot_term_cd "$REPLY"
}

zle -N dot-term-go-to _dot_term_go_to

_dot_term_cd_git_root() {
  local REPLY
  _git_root || return 0
  _dot_term_cd "$REPLY"
}

zle -N dot-term-cd-git-root _dot_term_cd_git_root

_dot_term_selection_start() {
  [[ -n $WEZTERM_PANE && -z $TMUX ]] || return 0
  printf '\e]1337;SetUserVar=ZLE_EDIT=MQ==\a'
}

_dot_term_selection_finish() {
  unset _WEZTERM_SELECTION_BUFFER _WEZTERM_SELECTION_CURSOR
  [[ -n $WEZTERM_PANE && -z $TMUX ]] || return 0
  printf '\e]1337;SetUserVar=ZLE_EDIT=MA==\a'
}

_dot_term_request_selection_delete() {
  [[ -n $WEZTERM_PANE && -z $TMUX ]] || return 0
  typeset -g _WEZTERM_SELECTION_BUFFER=$BUFFER _WEZTERM_SELECTION_CURSOR=$CURSOR
  ((++_WEZTERM_SELECTION_SERIAL))
  set_user_var ZLE_SELECTION_REQUEST "$_WEZTERM_SELECTION_SERIAL:$CURSOR:$BUFFER"
}

_dot_term_apply_selection_delete() {
  local reply='' char serial start end
  while read -rs -t 1 -k 1 char && [[ $char != $'\a' ]]; do reply+=$char; done
  [[ $char == $'\a' ]] || return 1
  serial=${reply%%:*}
  [[ $serial == "$_WEZTERM_SELECTION_SERIAL" && -n ${_WEZTERM_SELECTION_CURSOR-} ]] || return 0
  [[ $BUFFER == "$_WEZTERM_SELECTION_BUFFER" && $CURSOR == "$_WEZTERM_SELECTION_CURSOR" ]] || return 0
  unset _WEZTERM_SELECTION_BUFFER _WEZTERM_SELECTION_CURSOR
  start=${${reply#*:}%%:*} end=${reply##*:}
  if [[ $reply != <->:<->:<-> ]] || ((start >= end || end > $#BUFFER)); then
    # The selection is outside this line: replay the Backspace DotTerm withheld
    zle -U $'\x7f'
    return 0
  fi
  CURSOR=$start
  zle .set-mark-command
  CURSOR=$end
  zle motion-kill-selection
}

zle -N dot-term-request-selection-delete _dot_term_request_selection_delete
zle -N dot-term-apply-selection-delete _dot_term_apply_selection_delete
autoload -Uz add-zle-hook-widget
add-zle-hook-widget line-init _dot_term_selection_start
add-zle-hook-widget line-finish _dot_term_selection_finish

if [[ -n $WEZTERM_GO_TO ]]; then

  () {
    local REPLY
    _dot_term_go_to_dir "$WEZTERM_GO_TO" && builtin cd -- "$REPLY"
  }
  unset WEZTERM_GO_TO
fi
