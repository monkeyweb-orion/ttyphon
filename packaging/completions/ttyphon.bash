# Bash completion for ttyphon
_ttyphon() {
    local cur prev opts
    COMPREPLY=()
    cur="${COMP_WORDS[COMP_CWORD]}"
    prev="${COMP_WORDS[COMP_CWORD-1]}"
    opts="-c --config --print-default-config --shell-integration -e --shell -d --working-directory --font-size --opacity --lang --gpu --cpu --ipc --mcp --ipc-call --socket -V --version -h --help"

    case "${prev}" in
        -c|--config|--socket|-e|--shell)
            COMPREPLY=( $(compgen -f -- "${cur}") )
            return 0
            ;;
        -d|--working-directory)
            COMPREPLY=( $(compgen -d -- "${cur}") )
            return 0
            ;;
        --shell-integration)
            COMPREPLY=( $(compgen -W "bash zsh fish" -- "${cur}") )
            return 0
            ;;
        --lang)
            COMPREPLY=( $(compgen -W "auto pt-BR en-US es-ES fr-FR de-DE" -- "${cur}") )
            return 0
            ;;
    esac

    COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
}
complete -F _ttyphon ttyphon
