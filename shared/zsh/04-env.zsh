export CONFIG="$HOME/.config"
export DISABLE_MAGIC_FUNCTIONS=true
export NVM_DIR="$HOME/.config/nvm"
export ZSH="$HOME/.oh-my-zsh"
export ZSH_DISABLE_COMPFIX=true
export ZSH_AUTOSUGGEST_STRATEGY=(history)
export ZSH_AUTOSUGGEST_MANUAL_REBIND=1
export __VITE_ADDITIONAL_SERVER_ALLOWED_HOSTS=$HOST # hport: http://$HOST:PORT

has_cmd less &&
  export PAGER=less \
    LESS="-R -F --mouse --wheel-lines=3"
has_cmd hexcat &&
  export BAT_PAGER="hexcat --pager"
has_cmd nvim &&
  export MANPAGER='nvim +Man!' \
    MANWIDTH=999
has_cmd nvim &&
  export NVIM="$DOTFILES/shared/nvim" \
    EDITOR=nvim \
    SUDO_EDITOR="$(command -v nvim)"

if [[ -n $MACOS ]]; then
  export PQRS_ORG_CODE_SIGN_IDENTITY=328DA931088483D470314E48FF31DDB2195996EC
  export PQRS_ORG_INSTALLER_CODE_SIGN_IDENTITY=328DA931088483D470314E48FF31DDB2195996EC
  export APPLE_TEAM_ID=48XF26BUN9
fi

if [[ -n $LINUX ]]; then
  export DOCLING_MCP_CONVERSION_MODE=local
fi