alias cdi="cd $HOME/infra"

# Projects
alias cdpw="cd $HOME/dot/term"
alias cdwp="cd $HOME/dot/term"
alias cdpe="cd $PROJECTS/elvfast"
alias cdps="cd $PROJECTS/shucked"
alias cdpc="cd $PROJECTS/claude-usage-macos"

export APPKOM="$HOME/appkom"
alias cda="cd $APPKOM"

# llunde
export LLUNDE="$HOME/llunde"
export PYPARSER="$LLUNDE/pyparser"
alias cdl="cd  $LLUNDE"
alias cdlp="cd $PYPARSER"
alias cdlf="cd $LLUNDE/frontend"
alias cdlb="cd $LLUNDE/backend"

alias rr='direnv exec "$PYPARSER" "$LLUNDE/pyparser/.venv/bin/pyparser-review"'

# dot-term
alias ww="just --justfile $HOME/dot/term/justfile"

#ArchTeX
export ARCHTEX="$HOME/ArchTeX"

if [[ -n $MACOS ]]; then
  alias bi="bun --cwd $ARCHTEX/apps bun install"
  alias br="bun --cwd $ARCHTEX/apps bun run dev"
  alias bc="bun --cwd $ARCHTEX/apps bun check"
  alias bl="bun --cwd $ARCHTEX/apps bun run lint"
fi
