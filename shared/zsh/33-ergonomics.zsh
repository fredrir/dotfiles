snoop() {
  local file pick
  if (($#)); then
    [[ $1 == <-> ]] || {
      print -u2 "snoop: not a pid: $1"
      return 1
    }
    file=$(lsof -a -p "$1" -d 1 -Fn 2>/dev/null | sed -n 's/^n//p')
  else
    pick=$(snoop-f)
    [[ -n $pick ]] || {
      print -u2 "snoop: no agent commands running"
      return 1
    }
    pick=$(fzf --delimiter='\t' --with-nth=1..4 --no-multi --tac \
      --preview='tail -n 200 -f {5}' --preview-window='down,60%,follow,wrap' <<<"$pick") || return
    file=${pick##*$'\t'}
  fi

  if [[ ! -f $file ]]; then
    print -u2 "snoop: output is not a file: ${file:-unknown}"
    return 1
  fi
  tail -n +1 -f "$file"
}

snoop-f() {
  {
    ps -axww -o pid=,etime=,command=
    lsof -a -u "$USER" -d cwd,1 -Fpfn 2>/dev/null
  } | awk -v home="$HOME" '
    /^ *[0-9]/ {
      pid = $1; etime[pid] = $2
      sub(/^ *[0-9]+ +[^ ]+ /, "")
      wrapper[pid] = /shell-snapshots/
      if (wrapper[pid] && (i = index($0, "&& eval \047"))) {
        $0 = substr($0, i + 9)
        sub(/\047 < \/dev\/null.*$/, "")
        gsub(/\047"\047"\047/, "\047")
      }
      gsub(/\\012|\t/, " ")
      cmd[pid] = $0
      next
    }
    /^p/ { pid = substr($0, 2); next }
    /^f/ { fd = substr($0, 2); next }
    /^n/ && fd == "cwd" {
      dir[pid] = substr($0, 2)
      if (index(dir[pid], home) == 1) dir[pid] = "~" substr(dir[pid], length(home) + 1)
      next
    }
    /^n.*\/tasks\/.*\.output$/ && pid in cmd {
      file = substr($0, 2)
      if (!(file in owner) || wrapper[pid]) owner[file] = pid
    }
    END {
      for (file in owner) {
        pid = owner[file]
        printf "%s\t%s\t%s\t%s\t%s\n", pid, etime[pid], dir[pid], cmd[pid], file
      }
    }
  ' | sort -n
}
