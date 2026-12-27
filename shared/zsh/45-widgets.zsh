if has_cmd fzf && has_cmd rg; then
  _fzf_search() {
    emulate -L zsh
    local mode=${WIDGET##*_} next_mode query='' reload file line column
    local preview='bat --color=always --decorations=always --style=numbers'
    local -a opts result position

    zle -I
    {
      while true; do
        if [[ $mode == files ]]; then
          next_mode=grep
          reload='rg --files --null'
          opts=(--prompt='[ File ] ' --scheme=path --read0)
          has_cmd bat && opts+=(--preview="$preview --line-range=:200 -- {}")
        else
          next_mode=files
          reload='test -n {q} && rg --smart-case --column --no-heading --color=always --field-match-separator="\t" -- {q} . || true'
          opts=(
            --prompt='[ Text ] ' --disabled --ansi --bind "change:reload:$reload"
            --delimiter='\t' --with-nth='{1}:{2}:{3}: {4..}' --accept-nth=1..3
          )
          has_cmd bat && opts+=(--preview="$preview --highlight-line {2} -- {1}" --preview-window='+{2}/2')
        fi

        result=("${(@0)$(fzf --cycle --no-multi --print0 --print-query --query="$query" --expect="$_fzf_search_toggle_key" \
          --bind "start:reload:$reload" "${opts[@]}" </dev/null)}")
        [[ -n $result[2] ]] || break
        query=$result[1]
        mode=$next_mode
      done

      file=$result[3]
      [[ -n $file ]] || return 0
      if [[ $mode == grep ]]; then
        IFS=$'\t' read -r file line column <<<"$file"
        [[ $line == <-> && $column == <-> ]] || return 1
        position=("+call cursor($line,$column)")
      fi
      if has_cmd nvim; then
        command nvim "${position[@]}" -- "$file"
      else
        LBUFFER+="${(q)file} "
      fi
    } always {
      zle reset-prompt
    }
  }

  zle -N search_files _fzf_search
  zle -N search_grep _fzf_search
elif has_cmd fzf; then
  zle -A fzf-file-widget search_files
fi

if has_cmd atuin; then
  cached_eval atuin-init-no-bind atuin init zsh --disable-ctrl-r --disable-up-arrow --disable-ai
  (($+functions[_zsh_autosuggest_strategy_atuin])) && export ZSH_AUTOSUGGEST_STRATEGY=(history atuin)

  if [[ ${__atuin_pty_proxy_owns_tty:-0} != 1 && $functions[_atuin_preexec] == *'atuin history start --hook'* ]]; then
    _atuin_preexec() {
      exec {_atuin_start_fd}< <(ATUIN_SHELL=zsh atuin history start --hook -- "$1" 2>/dev/null)
      __atuin_preexec_time=${EPOCHREALTIME-}
    }
    _atuin_precmd() {
      local EXIT=$? __atuin_precmd_time=${EPOCHREALTIME-} duration=''
      ((${+_atuin_start_fd})) || return
      if [[ -n $__atuin_preexec_time && -n $__atuin_precmd_time ]]; then
        printf -v duration %.0f $(((__atuin_precmd_time - __atuin_preexec_time) * 1000000000))
        ((duration < 0)) && duration=0
      fi
      (
        local id
        IFS= read -r id <&$_atuin_start_fd && [[ -n $id ]] &&
          atuin history end --hook --exit $EXIT ${duration:+--duration=$duration} -- $id
      ) >/dev/null 2>&1 &!
      exec {_atuin_start_fd}<&-
      unset _atuin_start_fd
    }
  fi

  zle -A atuin-search search_history
fi