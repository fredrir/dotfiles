if has_cmd fzf; then
  fzf_default_completion=complete-word # shucked: ignore=C001
  export FZF_DEFAULT_OPTS="--height=40% --layout=reverse --border"

  has_cmd bat &&
    export FZF_CTRL_T_OPTS="--preview 'bat --color=always --style=numbers --line-range=:200 {} 2>/dev/null || ls --color=always {}'"

  _fzf_dir_preview="ls --color=always \"\$realpath\""

  if has_cmd eza; then
    _fzf_dir_preview="eza --color=always --icons=auto \"\$realpath\""

    zstyle ":completion:*" list-colors "${(@)${(@s.:.)EZA_COLORS}:#reset}"
  fi

  zstyle ':completion:*' menu no
  zstyle ':completion:*:descriptions' format '[%d]'
  zstyle ':completion:*:git-checkout:*' sort false

  zstyle ':fzf-tab:complete:cd:*' fzf-preview "$_fzf_dir_preview"
  zstyle ':fzf-tab:complete:z:*' fzf-preview "$_fzf_dir_preview"
  zstyle ':fzf-tab:*' fzf-flags '--height=60%'
  zstyle ':fzf-tab:complete:ga:argument-rest' default-color "${THEME_GIT}"
  zstyle ':fzf-tab:*' switch-group '<' '>'

  _ftb_prioritize_short_flags() {
    emulate -L zsh -o extended_glob
    (($#_ftb_complist > 1)) || return 0

    local nul=$'\0' esc=$'\e'
    local sgr="${esc}\[[0-9;:]#m"
    local short_pat="*${nul}(${sgr})#-[^-=[:space:]${esc}${nul}](${sgr})#(|=)(${sgr})#(|[[:space:]][^${nul}]#)${nul}*"
    local full_pat="*${nul}(${sgr})#-(-|[^-=[:space:]${esc}${nul}](${sgr})#(=[^[:space:]${esc}${nul}]|[^=[:space:]${esc}${nul}]))[^${nul}]#${nul}*"
    ((${_ftb_complist[(I)${~short_pat}]} && ${_ftb_complist[(I)${~full_pat}]})) || return 0

    local -a result=() group_entries=() short_flags=() full_flags=() flag_indices=() ordered=()
    local cur_prefix='' entry prefix body plain tok
    local -i idx n=$#_ftb_complist k changed=0

    for ((idx = 1; idx <= n + 1; idx++)); do
      if ((idx <= n)); then
        entry=$_ftb_complist[idx]
        prefix=${entry%%$'\0'*}
      fi

      if ((idx > n)) || { ((idx > 1)) && [[ $prefix != "$cur_prefix" ]]; }; then
        if (($#short_flags && $#full_flags)); then
          ordered=("${short_flags[@]}" "${full_flags[@]}")
          for ((k = 1; k <= $#flag_indices; k++)); do
            group_entries[flag_indices[k]]=$ordered[k]
          done
          changed=1
        fi
        result+=("${group_entries[@]}")
        group_entries=()
        short_flags=()
        full_flags=()
        flag_indices=()
        ((idx > n)) && break
      fi

      cur_prefix=$prefix
      group_entries+=("$entry")
      body=${entry#*$'\0'}
      body=${body%%$'\0'*}
      plain=${body//$~sgr/}
      tok=${plain%%[[:space:]]*}

      if [[ $tok == -[^-=](|=) ]]; then
        short_flags+=("$entry")
        flag_indices+=($#group_entries)
      elif [[ $tok == (--|-??*) ]]; then
        full_flags+=("$entry")
        flag_indices+=($#group_entries)
      fi
    done

    ((changed)) && _ftb_complist=("${result[@]}")
  }

  -ftb-generate-complist() {
    unfunction -- -ftb-generate-complist
    autoload +X -Uz -- -ftb-generate-complist || return
    functions[_ftb_orig_generate_complist]=$functions[-ftb-generate-complist]
    -ftb-generate-complist() {
      _ftb_orig_generate_complist "$@" || return
      _ftb_prioritize_short_flags
    }
    -ftb-generate-complist "$@"
  }

  unset _fzf_dir_preview
fi