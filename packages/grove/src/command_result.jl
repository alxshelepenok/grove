abstract type CommandValue end

struct CommandNull <: CommandValue end

struct CommandBool <: CommandValue
    value::Bool
end

struct CommandInteger <: CommandValue
    value::Int64
end

struct CommandFloat <: CommandValue
    value::Float64
end

struct CommandString <: CommandValue
    value::String
end

struct CommandList <: CommandValue
    values::Vector{CommandValue}
end

struct CommandDictionary <: CommandValue
    entries::Vector{Pair{String,CommandValue}}
end

struct CommandResult
    command::String
    exit_code::Int
    data::CommandValue
    diagnostics::Vector{Diagnostic}
    function CommandResult(command::AbstractString, exit_code::Integer, data::CommandValue,
                           diagnostics::Vector{Diagnostic}=Diagnostic[])
        name = String(command)
        isempty(name) && throw(ArgumentError("command result command is empty"))
        data isa Union{CommandNull,CommandDictionary} ||
            throw(ArgumentError("command result data must be a dictionary or null"))
        validate_command_value(data)
        new(name, Int(exit_code), data, diagnostics)
    end
end

function command_dictionary(entries::Vector{Pair{String,CommandValue}})::CommandDictionary
    CommandDictionary(entries)
end

function validate_command_value(value::CommandValue)::Nothing
    if value isa CommandFloat
        isfinite(value.value) ||
            throw(ArgumentError("command result contains a non-finite float"))
    elseif value isa CommandList
        foreach(validate_command_value, value.values)
    elseif value isa CommandDictionary
        keys = String[]
        for (key, entry) in value.entries
            key in keys &&
                throw(ArgumentError("command result contains duplicate key $(repr(key))"))
            push!(keys, key)
            validate_command_value(entry)
        end
    end
    nothing
end

abstract type ResultRenderer end

struct JsonResultRenderer <: ResultRenderer end

struct NestedTextResultRenderer <: ResultRenderer end

render_result(result::CommandResult, renderer::ResultRenderer)::String =
    render_result(renderer, result)

function render_result(::JsonResultRenderer, result::CommandResult)::String
    io = IOBuffer()
    print(io, "{\"version\":1,\"command\":")
    write_json_string(io, result.command)
    print(io, ",\"exitCode\":", result.exit_code, ",\"data\":")
    write_json_value(io, result.data)
    print(io, ",\"diagnostics\":[")
    for (index, diagnostic) in enumerate(result.diagnostics)
        index > 1 && write(io, ',')
        write_json_diagnostic(io, diagnostic)
    end
    print(io, "]}")
    String(take!(io))
end

function write_json_diagnostic(io::IO, diagnostic::Diagnostic)::Nothing
    print(io, "{\"severity\":")
    write_json_string(io, diagnostic.severity)
    print(io, ",\"code\":")
    write_json_string(io, diagnostic.code.name)
    print(io, ",\"issue\":")
    write_json_string(io, diagnostic.issue)
    if !isempty(diagnostic.details)
        print(io, ",\"details\":{")
        for (index, (key, value)) in enumerate(diagnostic.details)
            index > 1 && write(io, ',')
            write_json_string(io, key)
            write(io, ':')
            write_json_string(io, value)
        end
        write(io, '}')
    end
    write(io, '}')
    nothing
end

function write_json_value(io::IO, value::CommandValue)::Nothing
    if value isa CommandNull
        print(io, "null")
    elseif value isa CommandBool
        print(io, value.value ? "true" : "false")
    elseif value isa CommandInteger
        print(io, value.value)
    elseif value isa CommandFloat
        print(io, string(value.value))
    elseif value isa CommandString
        write_json_string(io, value.value)
    elseif value isa CommandList
        write(io, '[')
        for (index, entry) in enumerate(value.values)
            index > 1 && write(io, ',')
            write_json_value(io, entry)
        end
        write(io, ']')
    elseif value isa CommandDictionary
        write(io, '{')
        for (index, (key, entry)) in enumerate(value.entries)
            index > 1 && write(io, ',')
            write_json_string(io, key)
            write(io, ':')
            write_json_value(io, entry)
        end
        write(io, '}')
    end
    nothing
end

function write_json_string(io::IO, value::AbstractString)::Nothing
    write(io, '"')
    for character in String(value)
        if character == '"'
            print(io, "\\\"")
        elseif character == '\\'
            print(io, "\\\\")
        elseif character == '\b'
            print(io, "\\b")
        elseif character == '\t'
            print(io, "\\t")
        elseif character == '\n'
            print(io, "\\n")
        elseif character == '\f'
            print(io, "\\f")
        elseif character == '\r'
            print(io, "\\r")
        elseif UInt32(character) < 0x20 || character == '\u007f'
            print(io, "\\u", lpad(string(UInt32(character); base=16), 4, '0'))
        else
            write(io, character)
        end
    end
    write(io, '"')
    nothing
end

function render_result(::NestedTextResultRenderer, result::CommandResult)::String
    io = IOBuffer()
    path = String[]
    if result.data isa CommandDictionary
        if result.command == "dor"
            write_dor_dictionary(io, result.data.entries, path)
        else
            write_nested_dictionary(io, result.data.entries, 0, path)
        end
    end
    if !isempty(result.diagnostics)
        values = CommandValue[diagnostic_command_value(d) for d in result.diagnostics]
        write_nested_entry(io, "diagnostics", CommandList(values), 0, path)
    end
    String(take!(io))
end

function diagnostic_command_value(diagnostic::Diagnostic)::CommandDictionary
    entries = Pair{String,CommandValue}[
        "severity" => CommandString(diagnostic.severity),
        "code" => CommandString(diagnostic.code.name),
        "issue" => CommandString(diagnostic.issue),
    ]
    if !isempty(diagnostic.details)
        details = Pair{String,CommandValue}[
            key => CommandString(value) for (key, value) in diagnostic.details
        ]
        push!(entries, "details" => CommandDictionary(details))
    end
    CommandDictionary(entries)
end

function write_nested_dictionary(io::IO, entries::Vector{Pair{String,CommandValue}},
                                  depth::Int, path::Vector{String})::Nothing
    for (key, value) in entries
        write_nested_entry(io, key, value, depth, path)
    end
    nothing
end

function write_dor_dictionary(io::IO, entries::Vector{Pair{String,CommandValue}},
                              path::Vector{String})::Nothing
    conjuncts = dictionary_value(entries, "conjuncts")
    ready = dictionary_value(entries, "ready")
    readiness = conjuncts isa CommandList && ready isa CommandBool &&
        all(value -> readiness_line(value) !== nothing, conjuncts.values) ?
        (conjuncts.values, ready.value) : nothing

    for (key, value) in entries
        if key == "conjuncts" && readiness !== nothing
            write_readiness(io, "readiness", readiness[1], readiness[2], 0, path)
        elseif key != "ready" || readiness === nothing
            write_nested_entry(io, key, value, 0, path)
        end
    end
    nothing
end

function write_nested_entry(io::IO, key::String, value::CommandValue, depth::Int,
                            path::Vector{String})::Nothing
    if key == "readiness"
        parts = readiness_parts(value)
        if parts !== nothing
            write_readiness(io, key, parts[1], parts[2], depth, path)
            return nothing
        end
    end

    label = display_label(path, key)
    if !is_inline_key(label)
        write_multiline_key(io, label, depth)
        push!(path, key)
        write_nested_key_value(io, value, depth + 1, path)
        pop!(path)
        return nothing
    end
    write_indent(io, depth)
    print(io, label, ':')
    inline = inline_command_value(value)
    if inline === nothing
        write(io, '\n')
        push!(path, key)
        write_nested_value(io, value, depth + 1, path)
        pop!(path)
    else
        print(io, ' ', inline, '\n')
    end
    nothing
end

function readiness_parts(value::CommandValue)
    value isa CommandDictionary || return nothing
    conjuncts = dictionary_value(value.entries, "conjuncts")
    ready = dictionary_value(value.entries, "ready")
    conjuncts isa CommandList && ready isa CommandBool || return nothing
    all(entry -> readiness_line(entry) !== nothing, conjuncts.values) || return nothing
    (conjuncts.values, ready.value)
end

function dictionary_value(entries::Vector{Pair{String,CommandValue}}, key::String)
    index = findfirst(entry -> first(entry) == key, entries)
    index === nothing ? nothing : last(entries[index])
end

function write_readiness(io::IO, key::String, conjuncts::Vector{CommandValue}, ready::Bool,
                          depth::Int, path::Vector{String})::Nothing
    lines = String[readiness_line(value)::String for value in conjuncts]

    write_indent(io, depth)
    print(io, display_label(path, key), ":\n")
    write_indent(io, depth + 1)
    print(io, "Conjuncts:\n")
    for line in lines
        write_indent(io, depth + 2)
        print(io, "- ", line, '\n')
    end
    write_indent(io, depth + 1)
    print(io, "Ready: ", ready ? "⊤ (true)\n" : "⊥ (false)\n")
    nothing
end

function readiness_line(value::CommandValue)::Union{Nothing,String}
    value isa CommandDictionary || return nothing
    label = dictionary_value(value.entries, "label")
    ok = dictionary_value(value.entries, "ok")
    detail = dictionary_value(value.entries, "detail")
    label isa CommandString && ok isa CommandBool && detail isa CommandString || return nothing
    normalized_detail = normalize_readiness_detail(detail.value)
    suffix = isempty(normalized_detail) ? "" : " ($normalized_detail)"
    "$(ok.value ? "⊤" : "⊥") [$(label.value)$suffix]"
end

function normalize_readiness_detail(detail::String)::String
    startswith(detail, '(') && endswith(detail, ')') ? detail[2:prevind(detail, lastindex(detail))] :
    detail
end

function display_label(path::Vector{String}, key::String)::String
    if path == ["record", "attrs"]
        aliases = (
            "t_created" => "Created at",
            "t_updated" => "Updated at",
            "session_at" => "Session claimed at",
            "origin_id" => "Origin ID",
        )
        alias = findfirst(entry -> first(entry) == key, aliases)
        alias === nothing || return last(aliases[alias])
    elseif path == ["record", "fields"]
        aliases = (
            "ac" => "Acceptance criteria",
            "vm" => "Validation method",
        )
        alias = findfirst(entry -> first(entry) == key, aliases)
        alias === nothing || return last(aliases[alias])
    end

    aliases = (
        "acceptance" => "Acceptance criteria",
        "attrs" => "Attributes",
        "cv_series" => "Coefficient of variation series",
        "done_w" => "Completed work items",
        "dones" => "Completed work items",
        "dor" => "Definition of Ready",
        "exit" => "Exit criteria",
        "fitness" => "Fitness contribution",
        "id" => "ID",
        "id_filter" => "ID filter",
        "linked_das" => "Linked decisions and assumptions",
        "linked_decisions" => "Linked decisions",
        "n" => "Done threshold",
        "origin_id" => "Origin ID",
        "per_w" => "Per work item",
        "readiness" => "Definition of Ready",
        "repro" => "Reproduction",
        "stale_after_s" => "Stale after seconds",
        "ts" => "Timestamp",
        "tw" => "Treewidth",
        "tw_delta" => "Treewidth delta",
        "tw_now" => "Treewidth now",
        "w" => "Work",
        "waited_s" => "Waited seconds",
    )
    alias = findfirst(entry -> first(entry) == key, aliases)
    alias === nothing || return last(aliases[alias])
    uppercasefirst(replace(key, '_' => ' '))
end

function write_multiline_key(io::IO, key::String, depth::Int)::Nothing
    normalized = replace(replace(key, "\r\n" => "\n"), '\r' => '\n')
    for line in split(normalized, '\n'; keepempty=true)
        write_indent(io, depth)
        write(io, ':')
        isempty(line) || print(io, ' ', line)
        write(io, '\n')
    end
    nothing
end

function write_nested_key_value(io::IO, value::CommandValue, depth::Int,
                                path::Vector{String})::Nothing
    inline = inline_command_value(value)
    if inline === nothing
        write_nested_value(io, value, depth, path)
    elseif value isa Union{CommandList,CommandDictionary}
        write_indent(io, depth)
        print(io, inline, '\n')
    else
        write_block_string(io, inline, depth)
    end
    nothing
end

function is_inline_key(key::String)::Bool
    isempty(key) && return false
    strip(key) == key || return false
    occursin(r"[:\r\n]", key) && return false
    first(key) in ('-', '>', '[', '{', '#', ':') && return false
    true
end

function write_nested_value(io::IO, value::CommandValue, depth::Int,
                            path::Vector{String})::Nothing
    if value isa CommandString
        write_block_string(io, value.value, depth)
    elseif value isa CommandList
        write_nested_list(io, value.values, depth, path)
    elseif value isa CommandDictionary
        write_nested_dictionary(io, value.entries, depth, path)
    else
        error("non-inline command value")
    end
    nothing
end

function write_nested_list(io::IO, values::Vector{CommandValue}, depth::Int,
                           path::Vector{String})::Nothing
    for value in values
        write_indent(io, depth)
        write(io, '-')
        inline = inline_command_value(value)
        if inline === nothing
            write(io, '\n')
            write_nested_value(io, value, depth + 1, path)
        else
            print(io, ' ', inline, '\n')
        end
    end
    nothing
end

function inline_command_value(value::CommandValue)::Union{Nothing,String}
    value isa CommandNull && return "null"
    value isa CommandBool && return value.value ? "true" : "false"
    value isa CommandInteger && return string(value.value)
    value isa CommandFloat && return string(value.value)
    value isa CommandString && return needs_block_string(value.value) ? nothing : value.value
    value isa CommandList && isempty(value.values) && return "[]"
    value isa CommandDictionary && isempty(value.entries) && return "{}"
    nothing
end

function needs_block_string(value::String)::Bool
    isempty(value) || occursin('\n', value) || occursin('\r', value) ||
        strip(value) != value || value in ("[]", "{}")
end

function write_block_string(io::IO, value::String, depth::Int)::Nothing
    normalized = replace(replace(value, "\r\n" => "\n"), '\r' => '\n')
    for line in split(normalized, '\n'; keepempty=true)
        write_indent(io, depth)
        write(io, '>')
        isempty(line) || print(io, ' ', line)
        write(io, '\n')
    end
    nothing
end

function write_indent(io::IO, depth::Int)::Nothing
    for _ in 1:depth
        print(io, "    ")
    end
    nothing
end
