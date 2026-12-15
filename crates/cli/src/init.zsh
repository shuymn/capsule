_capsule_cleanup_fds() {
    emulate -L zsh
    if (( _CAPSULE_FD_OUT )); then
        zle -F $_CAPSULE_FD_OUT 2>/dev/null
        exec {_CAPSULE_FD_OUT}<&-
    fi
    if (( _CAPSULE_FD_IN )); then exec {_CAPSULE_FD_IN}>&-; fi
    _CAPSULE_FD_IN=0 _CAPSULE_FD_OUT=0 _CAPSULE_COPROC_PID=0
    _CAPSULE_RX='' _CAPSULE_TX='' _CAPSULE_PENDING='' _CAPSULE_LOCAL=''
}

_capsule_start_coproc() {
    emulate -L zsh
    unsetopt monitor bgnice
    _capsule_cleanup_fds
    coproc command "$_CAPSULE_BIN" worker
    _CAPSULE_COPROC_PID=$!
    disown %+
    local _capsule_raw_read _capsule_raw_write
    exec {_capsule_raw_write}>&p {_capsule_raw_read}<&p || return 1
    sysopen -r -o cloexec -u _CAPSULE_FD_OUT /dev/fd/$_capsule_raw_read
    sysopen -w -o cloexec -u _CAPSULE_FD_IN /dev/fd/$_capsule_raw_write
    exec {_capsule_raw_read}<&- {_capsule_raw_write}>&-
    coproc :
    wait $!
    if (( !_CAPSULE_FD_IN || !_CAPSULE_FD_OUT )) ||
       ! command "$_CAPSULE_BIN" fd-config <&$_CAPSULE_FD_OUT >&$_CAPSULE_FD_IN; then
        _capsule_cleanup_fds
        return 1
    fi
    zle -F $_CAPSULE_FD_OUT _capsule_async_callback
}

_capsule_snapshot() {
    emulate -L zsh
    unsetopt multibyte
    local -a _capsule_keys=(${(k)parameters[(R)*export*]}) _capsule_values
    local _capsule_k
    for _capsule_k in $_capsule_keys; do _capsule_values+=("${${(P)_capsule_k}%%$'\0'*}"); done
    _CAPSULE_SNAPSHOT="$PWD"$'\0'"${(pj:\0:)${(@)_capsule_keys:^_capsule_values}}"
    if (( ${#_CAPSULE_SNAPSHOT} > 261000 )); then
        _CAPSULE_SNAPSHOT=''
        return 1
    fi
    return 0
}

_capsule_flush() {
    emulate -L zsh
    unsetopt multibyte
    local -i _capsule_count=0 _capsule_code _capsule_round=0
    while (( _CAPSULE_FD_IN && _capsule_round++ < 2 )); do
        if [[ -z $_CAPSULE_TX ]]; then
            if [[ -n $_CAPSULE_PENDING ]]; then
                _CAPSULE_TX=$_CAPSULE_PENDING
                _CAPSULE_PENDING=''
            else
                _CAPSULE_TX=$_CAPSULE_LOCAL
                _CAPSULE_LOCAL=''
            fi
        fi
        [[ -n $_CAPSULE_TX ]] || return 0
        syswrite -o $_CAPSULE_FD_IN -c _capsule_count "$_CAPSULE_TX" 2>/dev/null
        _capsule_code=$?
        if (( _capsule_count >= ${#_CAPSULE_TX} )); then
            _CAPSULE_TX=''
        else
            _CAPSULE_TX=${_CAPSULE_TX[$((_capsule_count+1)),-1]}
        fi
        if (( _capsule_code == 2 )) &&
           [[ ${errnos[$ERRNO]} == EAGAIN || ${errnos[$ERRNO]} == EWOULDBLOCK ]]; then
            return 0
        fi
        if (( _capsule_code != 0 )); then
            _capsule_cleanup_fds
            return 1
        fi
    done
}

_capsule_send() {
    emulate -L zsh
    unsetopt multibyte
    [[ -n $_CAPSULE_SNAPSHOT ]] && (( _CAPSULE_FD_IN )) || return 0
    _CAPSULE_LAST_COLS=${COLUMNS:-80}
    _CAPSULE_LAST_KEYMAP=main
    [[ $KEYMAP == vicmd ]] && _CAPSULE_LAST_KEYMAP=vicmd
    local _capsule_tail=$_CAPSULE_LAST_COLS$'\t'$_CAPSULE_LAST_KEYMAP
    if [[ $1 == L ]]; then
        _CAPSULE_LOCAL=L$'\t'$_CAPSULE_GENERATION$'\t'$_capsule_tail$'\n'
    else
        _CAPSULE_LOCAL=''
        local _capsule_body=$_CAPSULE_GENERATION$'\t'$_CAPSULE_SNAP_ID$'\t'$_CAPSULE_LAST_EXIT$'\t'$_CAPSULE_DURATION_MS$'\t'$_capsule_tail
        if [[ $1 == S || $_CAPSULE_PENDING == S* ]]; then
            _CAPSULE_PENDING=S$'\t'$_capsule_body$'\t'${#_CAPSULE_SNAPSHOT}$'\n'$_CAPSULE_SNAPSHOT
        else
            _CAPSULE_PENDING=G$'\t'$_capsule_body$'\n'
        fi
    fi
    _capsule_flush
}

_capsule_owns_prompt() {
    [[ $PROMPT == "$_CAPSULE_FALLBACK" || $PROMPT == '${_CAPSULE_RENDERED}' || $PROMPT == "$_CAPSULE_RENDERED" ]]
}

_capsule_use_fallback() {
    if _capsule_owns_prompt && [[ $PROMPT != "$_CAPSULE_FALLBACK" ]]; then
        PROMPT=$_CAPSULE_FALLBACK
        _CAPSULE_CHANGED=1
    fi
    return 0
}

_capsule_apply_prompt() {
    local _capsule_rendered=$1$'\n'$2' ' _capsule_prompt
    if [[ $_CAPSULE_PROMPT_SUBST == on ]]; then _capsule_prompt='${_CAPSULE_RENDERED}'; else _capsule_prompt=$_capsule_rendered; fi
    if _capsule_owns_prompt && [[ $_CAPSULE_RENDERED != "$_capsule_rendered" || $PROMPT != "$_capsule_prompt" ]]; then
        PROMPT=$_capsule_prompt
        _CAPSULE_CHANGED=1
    fi
    _CAPSULE_RENDERED=$_capsule_rendered
}

_capsule_frame() {
    emulate -L zsh
    local _capsule_line=$1 _capsule_rest _capsule_generation _capsule_left1 _capsule_left2
    if [[ $_capsule_line == K ]]; then _capsule_flush; return; fi
    [[ $_capsule_line == R$'\t'* ]] || return 0
    _capsule_rest=${_capsule_line#*$'\t'}
    _capsule_generation=${_capsule_rest%%$'\t'*}
    [[ $_capsule_generation == $_CAPSULE_GENERATION ]] || return 0
    _capsule_rest=${_capsule_rest#*$'\t'}
    [[ $_capsule_rest == *$'\t'* ]] || return 0
    printf -v _capsule_left1 '%b' "${_capsule_rest%%$'\t'*}"
    _capsule_rest=${_capsule_rest#*$'\t'}
    printf -v _capsule_left2 '%b' "${_capsule_rest%%$'\t'*}"
    _capsule_apply_prompt "$_capsule_left1" "$_capsule_left2"
}

_capsule_async_callback() {
    emulate -L zsh
    unsetopt multibyte
    local _capsule_chunk _capsule_line
    local -i _capsule_code _capsule_round=0
    _CAPSULE_CHANGED=0
    while (( _CAPSULE_FD_OUT && _capsule_round++ < 8 )); do
        sysread -i $_CAPSULE_FD_OUT -s 4096 _capsule_chunk 2>/dev/null
        _capsule_code=$?
        if (( _capsule_code == 0 )); then
            _CAPSULE_RX+=$_capsule_chunk
            while [[ $_CAPSULE_RX == *$'\n'* ]]; do
                _capsule_line=${_CAPSULE_RX%%$'\n'*}
                _CAPSULE_RX=${_CAPSULE_RX#*$'\n'}
                if (( ${#_capsule_line} > 65536 )); then _capsule_cleanup_fds; break; fi
                _capsule_frame "$_capsule_line"
            done
            if (( ${#_CAPSULE_RX} > 65536 )); then _capsule_cleanup_fds; break; fi
        elif (( _capsule_code == 2 )) &&
             [[ ${errnos[$ERRNO]} == EAGAIN || ${errnos[$ERRNO]} == EWOULDBLOCK ]]; then
            break
        else
            _capsule_cleanup_fds
            break
        fi
    done
    if (( !_CAPSULE_FD_OUT )); then _capsule_use_fallback; fi
    (( _CAPSULE_CHANGED )) && zle reset-prompt 2>/dev/null
    return 0
}

_capsule_preexec() {
    _CAPSULE_CMD_START=$EPOCHREALTIME
}

_capsule_precmd() {
    _CAPSULE_LAST_EXIT=$?
    _CAPSULE_PROMPT_SUBST=${options[promptsubst]}
    emulate -L zsh
    _capsule_refresh_retained_prompt
    _CAPSULE_DURATION_MS=''
    if [[ -n $_CAPSULE_CMD_START ]]; then
        local -i _capsule_duration
        (( _capsule_duration = (EPOCHREALTIME - _CAPSULE_CMD_START) * 1000 ))
        (( _capsule_duration < 0 )) && _capsule_duration=0
        _CAPSULE_DURATION_MS=$_capsule_duration
        _CAPSULE_CMD_START=''
    fi
    print
    return 0
}

_capsule_run_precmd_hooks() {
    local _capsule_exit=$? _capsule_hook
    {
        for _capsule_hook in "${_CAPSULE_PRECMD_HOOKS[@]}"; do
            (( ${+functions[$_capsule_hook]} )) || continue
            () { return $_capsule_exit }
            "$_capsule_hook"
        done
        return 0
    } always {
        _capsule_finalize_prompt
    }
}

_capsule_add_zsh_hook() {
    emulate -L zsh
    if (( ! ${precmd_functions[(I)_capsule_run_precmd_hooks]} )); then
        _capsule_original_add_zsh_hook "$@"
        return $?
    fi
    local -a _capsule_native_hooks=("${precmd_functions[@]}")
    precmd_functions=("${_CAPSULE_PRECMD_HOOKS[@]}")
    {
        _capsule_original_add_zsh_hook "$@"
    } always {
        typeset -ga precmd_functions
        _CAPSULE_PRECMD_HOOKS=("${precmd_functions[@]}")
        precmd_functions=("${_capsule_native_hooks[@]}")
    }
}

_capsule_refresh_retained_prompt() {
    if _capsule_owns_prompt && [[ $PROMPT != "$_CAPSULE_FALLBACK" ]]; then
        if [[ $_CAPSULE_PROMPT_SUBST == on ]]; then PROMPT='${_CAPSULE_RENDERED}'; else PROMPT=$_CAPSULE_RENDERED; fi
    fi
    return 0
}

_capsule_finalize_prompt() {
    _CAPSULE_PROMPT_SUBST=${options[promptsubst]}
    emulate -L zsh
    (( _CAPSULE_GENERATION++ ))
    local _capsule_previous_snapshot=$_CAPSULE_SNAPSHOT
    if ! _capsule_snapshot; then
        _capsule_cleanup_fds
        _capsule_use_fallback
        return 0
    fi
    if (( !_CAPSULE_FD_IN )); then
        _capsule_use_fallback
        _capsule_start_coproc
        _capsule_previous_snapshot=''
    fi
    if [[ $_CAPSULE_SNAPSHOT != "$_capsule_previous_snapshot" ]]; then
        (( ++_CAPSULE_SNAP_ID ))
        [[ -z $_capsule_previous_snapshot ]] || _capsule_use_fallback
        _capsule_send S
    else
        _capsule_send G
    fi
    if (( _CAPSULE_FD_OUT )); then
        _capsule_refresh_retained_prompt
        _capsule_async_callback
    else
        _capsule_use_fallback
    fi
    return 0
}

_capsule_line_init() {
    [[ $CONTEXT != start ]] || _CAPSULE_CMD_START=''
}

_capsule_redraw() {
    emulate -L zsh
    local _capsule_keymap=main
    [[ $KEYMAP == vicmd ]] && _capsule_keymap=vicmd
    if [[ $_CAPSULE_LAST_COLS != ${COLUMNS:-80} || $_CAPSULE_LAST_KEYMAP != $_capsule_keymap ]]; then
        if ! _capsule_send L; then
            _CAPSULE_CHANGED=0
            _capsule_use_fallback
            (( _CAPSULE_CHANGED )) && zle reset-prompt 2>/dev/null
        fi
    fi
}

_capsule_init() {
    typeset -g _CAPSULE_PROMPT_SUBST=${options[promptsubst]}
    emulate -L zsh
    (( ${+_CAPSULE_FD_IN} )) && _capsule_cleanup_fds
    zmodload zsh/system || return
    zmodload zsh/parameter || return
    zmodload zsh/datetime || return
    typeset -gi ERRNO=0 _CAPSULE_GENERATION=0 _CAPSULE_SNAP_ID=0 _CAPSULE_LAST_EXIT=0
    typeset -gi _CAPSULE_FD_IN=0 _CAPSULE_FD_OUT=0 _CAPSULE_COPROC_PID=0
    typeset -gi _CAPSULE_CHANGED=0
    typeset -g _CAPSULE_RX='' _CAPSULE_TX='' _CAPSULE_PENDING='' _CAPSULE_LOCAL=''
    typeset -g _CAPSULE_SNAPSHOT='' _CAPSULE_CMD_START='' _CAPSULE_DURATION_MS=''
    typeset -g _CAPSULE_LAST_COLS='' _CAPSULE_LAST_KEYMAP='' _CAPSULE_RENDERED=''
    typeset -g _CAPSULE_FALLBACK=$'%~\n%# '
    PROMPT=$_CAPSULE_FALLBACK
    typeset -ga precmd_functions
    local _capsule_hook
    local -a _capsule_hooks
    for _capsule_hook in "${precmd_functions[@]}"; do
        case $_capsule_hook in
            _capsule_precmd|_capsule_finalize_prompt) ;;
            _capsule_run_precmd_hooks) _capsule_hooks+=("${_CAPSULE_PRECMD_HOOKS[@]}") ;;
            *) _capsule_hooks+=("$_capsule_hook") ;;
        esac
    done
    typeset -ga _CAPSULE_PRECMD_HOOKS=("${_capsule_hooks[@]}")
    precmd_functions=(_capsule_precmd _capsule_run_precmd_hooks)
    autoload -Uz add-zsh-hook
    add-zsh-hook -L precmd >/dev/null || return
    if [[ $functions[add-zsh-hook] != "$functions[_capsule_add_zsh_hook]" ]]; then
        functions[_capsule_original_add_zsh_hook]=$functions[add-zsh-hook]
        functions[add-zsh-hook]=$functions[_capsule_add_zsh_hook]
    fi
    preexec_functions=(_capsule_preexec "${(@)preexec_functions:#_capsule_preexec}")
    zshexit_functions=(_capsule_cleanup_fds "${(@)zshexit_functions:#_capsule_cleanup_fds}")
    autoload -Uz add-zle-hook-widget
    add-zle-hook-widget -d line-init _capsule_line_init 2>/dev/null
    add-zle-hook-widget -d line-pre-redraw _capsule_redraw 2>/dev/null
    add-zle-hook-widget -d keymap-select _capsule_redraw 2>/dev/null
    add-zle-hook-widget line-init _capsule_line_init
    add-zle-hook-widget line-pre-redraw _capsule_redraw
    add-zle-hook-widget keymap-select _capsule_redraw
}

_capsule_init
