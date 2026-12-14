const VALIDATOR_VERSION = 1
const VALIDATOR_ARTIFACTS = ("state.lock", "index.md", "journal.log", "glossary.md")
const VALIDATOR_DEFAULT_TIMEOUT_MS = 10_000
const VALIDATOR_DEFAULT_STDOUT_BYTES = 262_144
const VALIDATOR_DEFAULT_STDERR_BYTES = 65_536
const VALIDATOR_DEFAULT_DIAGNOSTIC_BYTES = 16_384
const VALIDATOR_CURRENT_COMMAND = Ref("")
const VALIDATOR_COMMAND_DIAGNOSTICS = Ref(Diagnostic[])

struct ValidatorConfig
    name::String
    command::Vector{String}
    timeout_ms::Int
    max_stdout_bytes::Int
    max_stderr_bytes::Int
    max_diagnostic_bytes::Int
end

struct ValidatorFinding
    issue::String
    details::Vector{Pair{String,String}}
end

struct ValidatorResult
    name::String
    status::String
    details::Vector{ValidatorFinding}
end

abstract type ValidatorRunner end

struct NativeValidatorRunner <: ValidatorRunner
end

function validator_config_error(reason::AbstractString)::Diagnostic
    normalized = strip(replace(String(reason), r"\s+" => " "))
    system_error("external validator configuration is invalid",
        Pair{String,String}["reason" => normalized])
end

function validator_runner_error(name::AbstractString, reason::AbstractString)::Diagnostic
    normalized = strip(replace(String(reason), r"\s+" => " "))
    system_error("external validator execution failed",
        Pair{String,String}["validator" => String(name), "reason" => normalized])
end

function validator_integer(entry::AbstractDict, key::String, default::Int)::Int
    value = get(entry, key, default)
    value isa Integer || throw(CliFailure(EXIT_ERR,
        validator_config_error("validator field '$key' must be an integer")))
    Int(value)
end

function parse_validator_config(entry::AbstractDict)::ValidatorConfig
    allowed = Set(["name", "command", "timeout_ms", "max_stdout_bytes",
        "max_stderr_bytes", "max_diagnostic_bytes"])
    unknown = setdiff(Set(String.(keys(entry))), allowed)
    isempty(unknown) || throw(CliFailure(EXIT_ERR,
        validator_config_error("validator contains unsupported field '$(first(sort!(collect(unknown))))'")))
    name = get(entry, "name", nothing)
    name isa AbstractString || throw(CliFailure(EXIT_ERR,
        validator_config_error("validator name is invalid")))
    n = String(name)
    (isempty(n) || ncodeunits(n) > 128 || any(iscntrl, n)) &&
        throw(CliFailure(EXIT_ERR, validator_config_error("validator name is invalid")))
    command = get(entry, "command", nothing)
    command isa AbstractVector || throw(CliFailure(EXIT_ERR,
        validator_config_error("validator '$n' command must contain 1 to 128 strings")))
    all(x -> x isa AbstractString, command) || throw(CliFailure(EXIT_ERR,
        validator_config_error("validator '$n' command contains an invalid string")))
    parts = String.(command)
    (isempty(parts) || length(parts) > 128) && throw(CliFailure(EXIT_ERR,
        validator_config_error("validator '$n' command must contain 1 to 128 strings")))
    any(x -> isempty(x) || ncodeunits(x) > 32_768 || occursin('\0', x), parts) &&
        throw(CliFailure(EXIT_ERR,
            validator_config_error("validator '$n' command contains an invalid string")))
    timeout_ms = validator_integer(entry, "timeout_ms", VALIDATOR_DEFAULT_TIMEOUT_MS)
    stdout_bytes = validator_integer(entry, "max_stdout_bytes", VALIDATOR_DEFAULT_STDOUT_BYTES)
    stderr_bytes = validator_integer(entry, "max_stderr_bytes", VALIDATOR_DEFAULT_STDERR_BYTES)
    diagnostic_bytes = validator_integer(entry, "max_diagnostic_bytes",
        VALIDATOR_DEFAULT_DIAGNOSTIC_BYTES)
    1 <= timeout_ms <= 300_000 || throw(CliFailure(EXIT_ERR,
        validator_config_error("validator '$n' timeout_ms is outside 1..=300000")))
    for (field, value) in (("max_stdout_bytes", stdout_bytes),
                           ("max_stderr_bytes", stderr_bytes))
        1 <= value <= 1_048_576 || throw(CliFailure(EXIT_ERR,
            validator_config_error("validator '$n' $field is outside 1..=1048576")))
    end
    1 <= diagnostic_bytes <= 65_536 || throw(CliFailure(EXIT_ERR,
        validator_config_error("validator '$n' max_diagnostic_bytes is outside 1..=65536")))
    ValidatorConfig(n, parts, timeout_ms, stdout_bytes, stderr_bytes, diagnostic_bytes)
end

function validator_home()::String
    abspath(get(ENV, "GROVE_HOME", joinpath(homedir(), ".grove")))
end

function load_validator_set()::Tuple{Vector{ValidatorConfig},String}
    path = joinpath(validator_home(), "validators.toml")
    ispath(path) || return ValidatorConfig[], validator_home()
    isfile(path) || throw(CliFailure(EXIT_ERR,
        validator_config_error("could not read config")))
    text = try
        read(path, String)
    catch e
        throw(CliFailure(EXIT_ERR, validator_config_error("could not read config: $(sprint(showerror, e))")))
    end
    isempty(strip(text)) && return ValidatorConfig[], dirname(realpath(path))
    parsed = try
        TOML.parse(text)
    catch e
        throw(CliFailure(EXIT_ERR,
            validator_config_error("malformed TOML: $(sprint(showerror, e))")))
    end
    Set(String.(keys(parsed))) ⊆ Set(["validators"]) || throw(CliFailure(EXIT_ERR,
        validator_config_error("malformed TOML: unsupported top-level field")))
    entries = get(parsed, "validators", nothing)
    entries isa AbstractVector || throw(CliFailure(EXIT_ERR,
        validator_config_error("validators must use literal [[validators]] array-of-table entries")))
    headers = collect(eachmatch(r"(?m)^\s*\[\[validators\]\]\s*(?:#.*)?$", text))
    length(headers) == length(entries) || throw(CliFailure(EXIT_ERR,
        validator_config_error("validators must use literal [[validators]] array-of-table entries")))
    configs = ValidatorConfig[]
    names = Set{String}()
    for entry in entries
        entry isa AbstractDict || throw(CliFailure(EXIT_ERR,
            validator_config_error("validators must use literal [[validators]] array-of-table entries")))
        config = parse_validator_config(entry)
        config.name in names && throw(CliFailure(EXIT_ERR,
            validator_config_error("duplicate validator name '$(config.name)'")))
        push!(names, config.name)
        push!(configs, config)
    end
    configs, dirname(realpath(path))
end

function managed_artifacts(root::AbstractString)::Dict{String,Union{Nothing,Vector{UInt8}}}
    dir = joinpath(root, ".grove")
    Dict{String,Union{Nothing,Vector{UInt8}}}(name =>
        (isfile(joinpath(dir, name)) ? read(joinpath(dir, name)) : nothing)
        for name in VALIDATOR_ARTIFACTS)
end

artifact_hash(bytes::Nothing) = nothing
artifact_hash(bytes::Vector{UInt8}) = bytes2hex(sha256(bytes))

function artifact_json(name::String, bytes)::StrMap
    StrMap{Any}(Pair{String,Any}[
        "name" => name,
        "present" => bytes !== nothing,
        "sha256" => artifact_hash(bytes),
        "bytes" => bytes === nothing ? nothing : Int.(bytes),
    ])
end

function validator_request(command::AbstractString, root::AbstractString, before,
                           candidate; full_state::Bool=false)::String
    before_entries = Any[artifact_json(name, before[name]) for name in VALIDATOR_ARTIFACTS]
    candidate_entries = Any[artifact_json(name, candidate[name]) for name in VALIDATOR_ARTIFACTS]
    delta = Any[]
    staged = String[]
    if !full_state
        for name in VALIDATOR_ARTIFACTS
            push!(delta, StrMap{Any}(Pair{String,Any}[
                "name" => name,
                "before_sha256" => artifact_hash(before[name]),
                "candidate_sha256" => artifact_hash(candidate[name]),
            ]))
            candidate[name] === nothing || push!(staged, name)
        end
    end
    intent = Pair{String,Any}["command" => String(command), "root" => abspath(root)]
    full_state && push!(intent, "mode" => "full-state")
    payload = StrMap{Any}(Pair{String,Any}[
        "version" => VALIDATOR_VERSION,
        "intent" => StrMap{Any}(intent),
        "before" => before_entries,
        "candidate" => candidate_entries,
        "delta" => delta,
        "staged_artifacts" => staged,
    ])
    io = IOBuffer()
    JSON.print(io, payload)
    println(io)
    String(take!(io))
end

function validator_command(config::ValidatorConfig, config_dir::AbstractString)::Vector{String}
    replace.(config.command, "\${config_dir}" => String(config_dir))
end

function execute_validator(::NativeValidatorRunner, config::ValidatorConfig,
                           config_dir::AbstractString, request::AbstractString)::Vector{UInt8}
    input_path, input = mktemp()
    output_path, output = mktemp()
    error_path, error = mktemp()
    close(input)
    close(output)
    close(error)
    try
        write(input_path, request)
        command = validator_command(config, config_dir)
        environment = Sys.iswindows() && haskey(ENV, "SYSTEMROOT") ?
            ["SystemRoot=$(ENV["SYSTEMROOT"])"] : String[]
        process = try
            open(input_path, "r") do stdin
                open(output_path, "w") do stdout
                    open(error_path, "w") do stderr
                        run(pipeline(setenv(Cmd(command), environment);
                            stdin=stdin, stdout=stdout, stderr=stderr); wait=false)
                    end
                end
            end
        catch e
            throw(CliFailure(EXIT_ERR,
                validator_runner_error(config.name, "could not start process: $(sprint(showerror, e))")))
        end
        started = time()
        failure = nothing
        while !process_exited(process)
            if filesize(output_path) > config.max_stdout_bytes
                failure = "stdout exceeded configured byte limit"
                break
            elseif filesize(error_path) > config.max_stderr_bytes
                failure = "stderr exceeded configured byte limit"
                break
            elseif (time() - started) * 1000 >= config.timeout_ms
                failure = "process timed out"
                break
            end
            sleep(0.002)
        end
        if failure !== nothing
            kill(process)
            wait(process)
            throw(CliFailure(EXIT_ERR, validator_runner_error(config.name, failure)))
        end
        wait(process)
        filesize(output_path) <= config.max_stdout_bytes || throw(CliFailure(EXIT_ERR,
            validator_runner_error(config.name, "stdout exceeded configured byte limit")))
        filesize(error_path) <= config.max_stderr_bytes || throw(CliFailure(EXIT_ERR,
            validator_runner_error(config.name, "stderr exceeded configured byte limit")))
        success(process) || throw(CliFailure(EXIT_ERR,
            validator_runner_error(config.name, "process exited with status $(process.exitcode)")))
        read(output_path)
    finally
        rm(input_path; force=true)
        rm(output_path; force=true)
        rm(error_path; force=true)
    end
end

function denial_finding(value::AbstractDict, max_bytes::Int)::ValidatorFinding
    Set(String.(keys(value))) ⊆ Set(["issue", "details"]) ||
        throw(ArgumentError("diagnostic contains unsupported field"))
    issue = get(value, "issue", nothing)
    issue isa AbstractString || throw(ArgumentError("diagnostic issue is invalid or too large"))
    finding_issue = String(issue)
    (isempty(finding_issue) || ncodeunits(finding_issue) > max_bytes || any(iscntrl, finding_issue)) &&
        throw(ArgumentError("diagnostic issue is invalid or too large"))
    parsed_details = Pair{String,String}[]
    rendered_bytes = ncodeunits(finding_issue)
    if haskey(value, "details")
        details = value["details"]
        details isa AbstractDict || throw(ArgumentError("diagnostic details must be an object"))
        for (key, detail) in details
            k = String(key)
            (isempty(k) || any(iscntrl, k)) &&
                throw(ArgumentError("diagnostic detail key is invalid"))
            detail isa AbstractString ||
                throw(ArgumentError("diagnostic detail values must be strings"))
            rendered_bytes += 4 + ncodeunits(k) + ncodeunits(String(detail))
            rendered_bytes <= max_bytes || throw(ArgumentError("diagnostic is too large"))
            push!(parsed_details, k => String(detail))
        end
    end
    ValidatorFinding(finding_issue, parsed_details)
end

function json_skip_space(bytes, index::Int)::Int
    while index <= length(bytes) && bytes[index] in (0x20, 0x09, 0x0a, 0x0d)
        index += 1
    end
    index
end

function json_scan_string(bytes, index::Int)::Tuple{String,Int}
    bytes[index] == UInt8('"') || throw(ArgumentError("expected string"))
    start = index
    index += 1
    while index <= length(bytes)
        if bytes[index] == UInt8('\\')
            index += 2
        elseif bytes[index] == UInt8('"')
            raw = String(Vector{UInt8}(bytes[start:index]))
            return String(JSON.parse(raw)), index + 1
        else
            index += 1
        end
    end
    throw(ArgumentError("unterminated string"))
end

function json_scan_value(bytes, index::Int)::Int
    index = json_skip_space(bytes, index)
    index <= length(bytes) || throw(ArgumentError("missing value"))
    if bytes[index] == UInt8('{')
        names = Set{String}()
        index = json_skip_space(bytes, index + 1)
        bytes[index] == UInt8('}') && return index + 1
        while true
            name, index = json_scan_string(bytes, index)
            name in names && throw(ArgumentError("duplicate object key '$name'"))
            push!(names, name)
            index = json_skip_space(bytes, index)
            bytes[index] == UInt8(':') || throw(ArgumentError("expected colon"))
            index = json_scan_value(bytes, index + 1)
            index = json_skip_space(bytes, index)
            bytes[index] == UInt8('}') && return index + 1
            bytes[index] == UInt8(',') || throw(ArgumentError("expected comma"))
            index = json_skip_space(bytes, index + 1)
        end
    elseif bytes[index] == UInt8('[')
        index = json_skip_space(bytes, index + 1)
        bytes[index] == UInt8(']') && return index + 1
        while true
            index = json_scan_value(bytes, index)
            index = json_skip_space(bytes, index)
            bytes[index] == UInt8(']') && return index + 1
            bytes[index] == UInt8(',') || throw(ArgumentError("expected comma"))
            index = json_skip_space(bytes, index + 1)
        end
    elseif bytes[index] == UInt8('"')
        _, index = json_scan_string(bytes, index)
        return index
    end
    while index <= length(bytes) &&
          !(bytes[index] in (UInt8(','), UInt8(']'), UInt8('}'), 0x20, 0x09, 0x0a, 0x0d))
        index += 1
    end
    index
end

function reject_duplicate_json_keys(text::String)::Nothing
    bytes = codeunits(text)
    index = json_scan_value(bytes, 1)
    json_skip_space(bytes, index) == length(bytes) + 1 ||
        throw(ArgumentError("multiple JSON values"))
    nothing
end

function validator_result(config::ValidatorConfig,
                          bytes::Vector{UInt8})::Union{Nothing,Vector{ValidatorFinding}}
    isvalid(String, bytes) || throw(CliFailure(EXIT_ERR,
        validator_runner_error(config.name, "stdout is not valid UTF-8")))
    text = String(bytes)
    value = try
        JSON.parse(text)
    catch e
        throw(CliFailure(EXIT_ERR,
            validator_runner_error(config.name, "invalid result JSON: $(sprint(showerror, e))")))
    end
    try
        reject_duplicate_json_keys(text)
    catch e
        throw(CliFailure(EXIT_ERR,
            validator_runner_error(config.name, "invalid result JSON: $(sprint(showerror, e))")))
    end
    value isa AbstractDict || throw(CliFailure(EXIT_ERR,
        validator_runner_error(config.name, "result must be an object")))
    Set(String.(keys(value))) == Set(["version", "decision", "diagnostics"]) ||
        throw(CliFailure(EXIT_ERR,
            validator_runner_error(config.name, "result contains unsupported or missing fields")))
    version = value["version"]
    version isa Integer && !(version isa Bool) || throw(CliFailure(EXIT_ERR,
        validator_runner_error(config.name, "result field 'version' must be an integer")))
    version == VALIDATOR_VERSION || throw(CliFailure(EXIT_ERR,
        validator_runner_error(config.name, "result version is unsupported")))
    decision = value["decision"]
    decision isa AbstractString || throw(CliFailure(EXIT_ERR,
        validator_runner_error(config.name, "result field 'decision' must be a string")))
    diagnostics = value["diagnostics"]
    diagnostics isa AbstractVector || throw(CliFailure(EXIT_ERR,
        validator_runner_error(config.name, "result field 'diagnostics' must be an array")))
    parsed = try
        ValidatorFinding[denial_finding(d, config.max_diagnostic_bytes) for d in diagnostics]
    catch e
        throw(CliFailure(EXIT_ERR,
            validator_runner_error(config.name, sprint(showerror, e))))
    end
    if decision == "allow"
        isempty(parsed) || throw(CliFailure(EXIT_ERR,
            validator_runner_error(config.name, "allow result must have no diagnostics")))
        return nothing
    end
    decision == "deny" || throw(CliFailure(EXIT_ERR,
        validator_runner_error(config.name, "result decision is unsupported")))
    isempty(parsed) && throw(CliFailure(EXIT_ERR,
        validator_runner_error(config.name, "deny result must contain a diagnostic")))
    parsed
end

function run_validator(config::ValidatorConfig, config_dir::AbstractString,
                       request::AbstractString;
                       runner::ValidatorRunner=NativeValidatorRunner())::Union{Nothing,Vector{ValidatorFinding}}
    validator_result(config, execute_validator(runner, config, config_dir, request))
end

function enforce_validators(command::AbstractString, root::AbstractString, before,
                            candidate)::Nothing
    validators, config_dir = load_validator_set()
    isempty(validators) && return nothing
    request = validator_request(command, root, before, candidate)
    results = ValidatorResult[]
    for validator in validators
        findings = try
            run_validator(validator, config_dir, request)
        catch e
            e isa CliFailure || rethrow()
            push!(results, ValidatorResult(validator.name, "error", ValidatorFinding[]))
            throw(CliFailure(e.code, e.diag, validation_data(results)))
        end
        if findings === nothing
            push!(results, ValidatorResult(validator.name, "allow", ValidatorFinding[]))
        else
            push!(results, ValidatorResult(validator.name, "deny", findings))
            throw(CliFailure(EXIT_ERR, invariant_error("external validator denied candidate"),
                validation_data(results)))
        end
    end
    nothing
end

function validator_finding_value(finding::ValidatorFinding)::CommandDictionary
    entries = Pair{String,CommandValue}["issue" => CommandString(finding.issue)]
    if !isempty(finding.details)
        details = Pair{String,CommandValue}[
            key => CommandString(value) for (key, value) in finding.details
        ]
        push!(entries, "details" => CommandDictionary(details))
    end
    CommandDictionary(entries)
end

function validator_result_value(result::ValidatorResult)::CommandDictionary
    CommandDictionary(Pair{String,CommandValue}[
        "name" => CommandString(result.name),
        "status" => CommandString(result.status),
        "details" => CommandList(CommandValue[
            validator_finding_value(finding) for finding in result.details
        ]),
    ])
end

function validation_data(results::Vector{ValidatorResult})::CommandDictionary
    CommandDictionary(Pair{String,CommandValue}[
        "validators" => CommandList(CommandValue[
            validator_result_value(result) for result in results
        ]),
    ])
end

function emit_validation_result(ctx::CliCtx, code::Int, results::Vector{ValidatorResult},
                                diagnostics::Vector{Diagnostic})::Int
    data = validation_data(results)
    if CANONICAL_COMMAND[] !== nothing
        CANONICAL_DATA[] = data
        append!(CANONICAL_DIAGNOSTICS[], diagnostics)
        return code
    end
    result = CommandResult("validate", code, data, diagnostics)
    renderer = ctx.json ? JsonResultRenderer() : NestedTextResultRenderer()
    print(render_result(result, renderer))
    code
end

function emit_validation_failure(ctx::CliCtx, code::Int, diagnostic::Diagnostic)::Int
    diagnostics = take_validation_diagnostics()
    push!(diagnostics, diagnostic)
    if CANONICAL_COMMAND[] !== nothing
        CANONICAL_DATA[] = CommandNull()
        append!(CANONICAL_DIAGNOSTICS[], diagnostics)
        return code
    end
    result = CommandResult("validate", code, CommandNull(), diagnostics)
    renderer = ctx.json ? JsonResultRenderer() : NestedTextResultRenderer()
    print(render_result(result, renderer))
    code
end

function take_validation_diagnostics()::Vector{Diagnostic}
    diagnostics = VALIDATOR_COMMAND_DIAGNOSTICS[]
    VALIDATOR_COMMAND_DIAGNOSTICS[] = Diagnostic[]
    diagnostics
end

function cmd_validate(ctx::CliCtx, pos, kw)::Int
    isempty(pos) && isempty(kw) || return fusage(ctx, "validate", "usage: grove validate")
    current = managed_artifacts(ctx.root)
    current["state.lock"] === nothing && return emit_validation_failure(ctx, EXIT_ERR,
        system_error("lock file is absent, initialize the project first",
            Pair{String,String}["path" => lockpath(ctx)]))
    validators, config_dir = try
        load_validator_set()
    catch e
        e isa CliFailure || rethrow()
        return emit_validation_failure(ctx, e.code, e.diag)
    end
    request = validator_request("validate", ctx.root, current, current; full_state=true)
    results = ValidatorResult[]
    diagnostics = take_validation_diagnostics()
    for validator in validators
        try
            denial = run_validator(validator, config_dir, request)
            if denial === nothing
                push!(results, ValidatorResult(validator.name, "allow", ValidatorFinding[]))
            else
                push!(results, ValidatorResult(validator.name, "deny", denial))
            end
        catch e
            e isa CliFailure || rethrow()
            push!(results, ValidatorResult(validator.name, "error", ValidatorFinding[]))
            push!(diagnostics, e.diag)
        end
    end
    code = any(r -> r.status == "error", results) ? EXIT_ERR :
        any(r -> r.status == "deny", results) ? EXIT_INVARIANT : EXIT_OK
    emit_validation_result(ctx, code, results, diagnostics)
end
