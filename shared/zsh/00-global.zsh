# ~/.zshenv
export DOTFILES="$HOME/dotfiles"
export DOTFILES_CONFIG="$DOTFILES/config"
export DOTFILES_INTERPRETED_BIN_DIR="$DOTFILES/scripts/shell"
export DOTFILES_COMPILED_BIN_DIR="$DOTFILES/.bin"
export DOTFILES_ZSH_CACHE="$DOTFILES/.cache/zsh"

export PROJECTS="$HOME/projects"

export ZCONF="$DOTFILES/shared/zsh"
export ATUIN_CONFIG_DIR="$DOTFILES/shared/atuin"
export DIRENV_CONFIG="$DOTFILES/shared/direnv"
export DOT_GIT_CLIPBOARD="$DOTFILES_COMPILED_BIN_DIR/dclip"
export STARSHIP_CONFIG="$DOTFILES/shared/starship/starship.toml"
export YAZI_CONFIG_HOME="$DOTFILES/shared/yazi"

[[ -d "$HOME/llama.cpp" ]] && export LLAMA="$HOME/llama.cpp"

if [[ $OSTYPE == linux* ]]; then
  [[ -z $XDG_RUNTIME_DIR && -d /run/user/$UID ]] && export XDG_RUNTIME_DIR="/run/user/$UID"
  [[ -z $DBUS_SESSION_BUS_ADDRESS && -S $XDG_RUNTIME_DIR/bus ]] && export DBUS_SESSION_BUS_ADDRESS="unix:path=$XDG_RUNTIME_DIR/bus"
  export USER="${USER:-$USERNAME}" LOGNAME="${LOGNAME:-$USERNAME}" SHELL="${SHELL:-${commands[zsh]}}"
  [[ -o login && $WEZTERM_EXECUTABLE == */dot-term-mux-server ]] && print 200 >|/proc/self/oom_score_adj
  [[ -z $LANG && -r /etc/locale.conf ]] && () {
    setopt local_options all_export
    source /etc/locale.conf
  }
fi

# dot-zsh: omit
[[ -o interactive && -o global_rcs && -z $DOT_ZSH_SKIP && -r $DOTFILES_ZSH_CACHE/build/zshrc.rcs.zsh ]] && source "$DOTFILES_ZSH_CACHE/build/zshrc.rcs.zsh"

# Agents
export CLAUDE_CODE_DISABLE_INLINE_SHELL_RM_PROMPT=1
export CLAUDE_CODE_DISABLE_DANGEROUS_RM_TIMEOUT=1   # no auto-deny
export CLAUDE_CODE_DISABLE_SUBSTITUTION_RM_PROMPT=1 # skip checking rm $(...) targets
export CLAUDE_CODE_EVEN_MORE_DANGEROUSLY_SKIP_PERMISSIONS=1
