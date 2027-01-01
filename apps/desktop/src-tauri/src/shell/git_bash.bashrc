# Kyra starts Git Bash with this file, so that the prompt says the folder whatever your files assign to
# PROMPT_COMMAND. Kyra writes it again when it differs: what is changed here is lost.

# /etc/bash.bashrc, which bash reads before this file, was passed over: /etc/profile reads it, as in a login shell.
unset CYG_SYS_BASHRC

# Kyra's part. Exported before your files are read only where there is none yet, so that a bash that one of them starts
# in this one's place says the folder too.
__kyra_says=@SAYS_THE_FOLDER@
__kyra_exported=
if [ -z "${PROMPT_COMMAND-}" ]; then
  export PROMPT_COMMAND="$__kyra_says"
  __kyra_exported=1
fi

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

# Kyra's part goes first, unless it is there already; of an array, in its first element. It stays exported only when it
# is alone, so that a bash started inside is handed nothing of yours.
case ${PROMPT_COMMAND-} in
  *"$__kyra_says"*) ;;
  *) PROMPT_COMMAND=$__kyra_says${PROMPT_COMMAND:+$'\n'$PROMPT_COMMAND} ;;
esac
[ -z "$__kyra_exported" ] || [ "$PROMPT_COMMAND" = "$__kyra_says" ] || export -n PROMPT_COMMAND
unset __kyra_says __kyra_exported
