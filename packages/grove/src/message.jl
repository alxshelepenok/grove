struct DiagCode
    name::String
    function DiagCode(name::String)
        name in ("SYSTEM", "INTERFACE", "INVARIANT", "OPERATIONAL") ||
            throw(ArgumentError("bad diagnostic code $(repr(name))"))
        new(name)
    end
end

const CODE_SYSTEM = DiagCode("SYSTEM")
const CODE_INTERFACE = DiagCode("INTERFACE")
const CODE_INVARIANT = DiagCode("INVARIANT")
const CODE_OPERATIONAL = DiagCode("OPERATIONAL")

const DIAG_CODES = (CODE_SYSTEM, CODE_INTERFACE, CODE_INVARIANT, CODE_OPERATIONAL)

Base.string(c::DiagCode) = c.name

const DIAG_FORBIDDEN_CHARS = (';', ':', '\u2014')

function diag_code_from_name(s::AbstractString)::Union{DiagCode,Nothing}
    for c in DIAG_CODES
        c.name == String(s) && return c
    end
    return nothing
end

function contains_cli_invocation(text::AbstractString)::Bool
    s = String(text)
    i = firstindex(s)
    while true
        pos = findnext("grove", s, i)
        pos === nothing && return false
        start = pos[1]
        stop = start + length("grove") - 1
        after_ok = stop >= lastindex(s) || !(isnumeric(s[nextind(s, stop)]) || isletter(s[nextind(s, stop)]))
        before_ok = start == firstindex(s) || !(isnumeric(s[prevind(s, start)]) || isletter(s[prevind(s, start)]) || s[prevind(s, start)] == '-')
        if after_ok && before_ok
            j = nextind(s, stop)
            while j <= lastindex(s) && (s[j] == '`' || s[j] == '"' || isspace(s[j]))
                j = nextind(s, j)
            end
            tok = IOBuffer()
            k = j
            while k <= lastindex(s) && (islowercase(s[k]) || s[k] == '_' || s[k] == '-')
                write(tok, s[k])
                k = nextind(s, k)
            end
            token = String(take!(tok))
            if !isempty(token) && haskey(COMMANDS, token)
                return true
            end
        end
        i = nextind(s, start)
    end
end

function validate_diag_issue(issue::AbstractString)::Nothing
    value = String(issue)
    isempty(strip(value)) && throw(ArgumentError("issue is empty"))
    for c in value
        c in DIAG_FORBIDDEN_CHARS && throw(ArgumentError("issue contains forbidden character $(escape_string(string(c)))"))
    end
    contains_cli_invocation(value) && throw(ArgumentError("issue invokes a CLI command"))
    nothing
end

struct Diagnostic
    severity::String
    code::DiagCode
    issue::String
    details::Vector{Pair{String,String}}
end

function diagnostic(severity::AbstractString, code::DiagCode, issue::AbstractString)::Diagnostic
    sev = String(severity)
    sev in ("error", "warning", "info") ||
        throw(ArgumentError("bad diagnostic severity $(repr(sev))"))
    value = String(issue)
    validate_diag_issue(value)
    Diagnostic(sev, code, value, Pair{String,String}[])
end

function diagnostic(severity::AbstractString, code::DiagCode, issue::AbstractString,
                     details::Vector{Pair{String,String}})::Diagnostic
    sev = String(severity)
    sev in ("error", "warning", "info") ||
        throw(ArgumentError("bad diagnostic severity $(repr(sev))"))
    value = String(issue)
    validate_diag_issue(value)
    Diagnostic(sev, code, value, details)
end

diag_error(code::DiagCode, issue::AbstractString) = diagnostic("error", code, issue)
diag_warning(code::DiagCode, issue::AbstractString) = diagnostic("warning", code, issue)
diag_info(code::DiagCode, issue::AbstractString) = diagnostic("info", code, issue)
diag_error(code::DiagCode, issue::AbstractString, details::Vector{Pair{String,String}}) =
    diagnostic("error", code, issue, details)
diag_warning(code::DiagCode, issue::AbstractString, details::Vector{Pair{String,String}}) =
    diagnostic("warning", code, issue, details)
diag_info(code::DiagCode, issue::AbstractString, details::Vector{Pair{String,String}}) =
    diagnostic("info", code, issue, details)

system_error(issue::AbstractString) = diag_error(CODE_SYSTEM, issue)
system_warning(issue::AbstractString) = diag_warning(CODE_SYSTEM, issue)
interface_error(issue::AbstractString) = diag_error(CODE_INTERFACE, issue)
invariant_error(issue::AbstractString) = diag_error(CODE_INVARIANT, issue)
operational_info(issue::AbstractString) = diag_info(CODE_OPERATIONAL, issue)
operational_warning(issue::AbstractString) = diag_warning(CODE_OPERATIONAL, issue)
system_error(issue::AbstractString, details::Vector{Pair{String,String}}) =
    diag_error(CODE_SYSTEM, issue, details)
system_warning(issue::AbstractString, details::Vector{Pair{String,String}}) =
    diag_warning(CODE_SYSTEM, issue, details)
interface_error(issue::AbstractString, details::Vector{Pair{String,String}}) =
    diag_error(CODE_INTERFACE, issue, details)
invariant_error(issue::AbstractString, details::Vector{Pair{String,String}}) =
    diag_error(CODE_INVARIANT, issue, details)
operational_info(issue::AbstractString, details::Vector{Pair{String,String}}) =
    diag_info(CODE_OPERATIONAL, issue, details)
operational_warning(issue::AbstractString, details::Vector{Pair{String,String}}) =
    diag_warning(CODE_OPERATIONAL, issue, details)

function raw_diag(severity::AbstractString, code::DiagCode, issue::AbstractString)::Diagnostic
    sev = String(severity)
    sev in ("error", "warning", "info") ||
        throw(ArgumentError("bad diagnostic severity $(repr(sev))"))
    Diagnostic(sev, code, String(issue), Pair{String,String}[])
end

function render_diag(d::Diagnostic)::String
    io = IOBuffer()
    print(io, d.severity, ' ', d.code.name, ' ', d.issue)
    for (k, v) in d.details
        print(io, '\n', "  ", k, '=', v)
    end
    String(take!(io))
end

function json_escape_diag(s::AbstractString)::String
    io = IOBuffer()
    for c in String(s)
        if c == '"'
            write(io, "\\\"")
        elseif c == '\\'
            write(io, "\\\\")
        elseif c == '\n'
            write(io, "\\n")
        elseif c == '\r'
            write(io, "\\r")
        elseif c == '\t'
            write(io, "\\t")
        elseif c < ' '
            print(io, "\\u", lpad(string(UInt32(c); base = 16), 4, '0'))
        else
            write(io, c)
        end
    end
    String(take!(io))
end

function diag_json_str(d::Diagnostic)::String
    io = IOBuffer()
    print(io, "{\"severity\":\"", json_escape_diag(d.severity),
        "\",\"code\":\"", json_escape_diag(d.code.name),
        "\",\"issue\":\"", json_escape_diag(d.issue), "\"")
    if !isempty(d.details)
        print(io, ",\"details\":{")
        for (i, (k, v)) in enumerate(d.details)
            i > 1 && print(io, ",")
            print(io, '"', json_escape_diag(k), "\":\"", json_escape_diag(v), '"')
        end
        print(io, '}')
    end
    print(io, '}')
    String(take!(io))
end

"""Insertion-ordered string map so JSON field order matches the Rust emitter."""
struct StrMap{V} <: AbstractDict{String,V}
    kvs::Vector{Pair{String,V}}
end

StrMap(kvs::Vector{Pair{String,String}}) = StrMap{String}(kvs)

Base.length(m::StrMap) = length(m.kvs)
Base.iterate(m::StrMap, i::Int = 1) = i <= length(m.kvs) ? (m.kvs[i], i + 1) : nothing
Base.haskey(m::StrMap, k::AbstractString) = any(p -> p.first == String(k), m.kvs)
function Base.getindex(m::StrMap, k::AbstractString)
    i = findfirst(p -> p.first == String(k), m.kvs)
    i === nothing && throw(KeyError(String(k)))
    return m.kvs[i].second
end
Base.get(m::StrMap, k::AbstractString, def) = begin
    i = findfirst(p -> p.first == String(k), m.kvs)
    i === nothing ? def : m.kvs[i].second
end
Base.keys(m::StrMap) = String[p.first for p in m.kvs]
Base.values(m::StrMap) = Any[p.second for p in m.kvs]

function diag_json_obj(d::Diagnostic)::StrMap
    kvs = Pair{String,Any}[
        "severity" => String(d.severity),
        "code" => d.code.name,
        "issue" => d.issue,
    ]
    isempty(d.details) || push!(kvs, "details" => StrMap(Pair{String,String}[String(k) => String(v) for (k, v) in d.details]))
    StrMap{Any}(kvs)
end
