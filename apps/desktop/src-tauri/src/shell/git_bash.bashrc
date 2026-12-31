# Kyra starts Git Bash with this file, so that the prompt says the folder whatever your files assign to
# PROMPT_COMMAND. Kyra writes it again when it differs: what is changed here is lost.

# /etc/bash.bashrc, which bash reads before this file, was passed over: /etc/profile reads it, as in a login shell.
unset CYG_SYS_BASHRC

# `|| :`, since under a `set -e` the status of a file read from here would end the shell, which a login shell never does.
[ -r /etc/profile ] && . /etc/profile || :
if [ -r ~/.bash_profile ]; then
  . ~/.bash_profile || :
elif [ -r ~/.bash_login ]; then
  . ~/.bash_login || :
elif [ -r ~/.profile ]; then
  . ~/.profile || :
fi

# A login shell reads ~/.bash_logout on its way out. An EXIT trap of yours stays instead.
[ -n "$(trap -p EXIT)" ] || trap '[ ! -r ~/.bash_logout ] || . ~/.bash_logout' EXIT

# Kyra's part goes first; of an array, in its first element. It is exported only where there was none of yours, so that
# a bash started inside says its folder too and is handed nothing of yours.
__kyra_says=@SAYS_THE_FOLDER@
if [ -z "${PROMPT_COMMAND-}" ]; then
  export PROMPT_COMMAND="$__kyra_says"
else
  PROMPT_COMMAND=$__kyra_says$'\n'$PROMPT_COMMAND
fi
unset __kyra_says
