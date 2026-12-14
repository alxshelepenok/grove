const VALIDATOR_FIXTURE_TIMEOUT_MS = 60_000

function validator_fixture_config(home::AbstractString, entries)
    helper = joinpath(@__DIR__, "fixtures", "validator_helper.jl")
    julia = joinpath(Sys.BINDIR, Base.julia_exename())
    project = normpath(joinpath(@__DIR__, ".."))
    io = IOBuffer()
    for (name, mode, capture) in entries
        println(io, "[[validators]]")
        println(io, "name = ", repr(name))
        command = isempty(capture) ?
            [julia, "--startup-file=no", "--project=$project", helper, mode] :
            [julia, "--startup-file=no", "--project=$project", helper, mode, capture]
        println(io, "command = ", repr(command))
        println(io, "timeout_ms = ", VALIDATOR_FIXTURE_TIMEOUT_MS)
    end
    write(joinpath(home, "validators.toml"), String(take!(io)))
end

function validator_artifacts(root::AbstractString)
    dir = joinpath(root, ".grove")
    [isfile(joinpath(dir, name)) ? read(joinpath(dir, name)) : nothing
     for name in M.VALIDATOR_ARTIFACTS]
end

@testset "Validators: candidate allow deny and canonical request" begin
    saved = get(ENV, "GROVE_HOME", nothing)
    home = mktempdir()
    root = mktempdir()
    capture = joinpath(home, "request.json")
    try
        ENV["GROVE_HOME"] = home
        @test M.main(["init", "--root=$root", "--quiet"]) == M.EXIT_OK
        validator_fixture_config(home, [("capture", "allow", capture)])
        config = read(joinpath(home, "validators.toml"), String)
        @test occursin("timeout_ms = 60000", config)
        @test M.main(["add", "q", "--title=allowed", "--root=$root", "--quiet"]) == M.EXIT_OK
        request = read(capture, String)
        payload = JSON.parse(request)
        @test payload["version"] == M.VALIDATOR_VERSION
        @test !haskey(payload, "protocol")
        @test payload["intent"]["command"] == "add"
        @test payload["intent"]["root"] == abspath(root)
        @test [x["name"] for x in payload["before"]] == collect(M.VALIDATOR_ARTIFACTS)
        @test [x["name"] for x in payload["candidate"]] == collect(M.VALIDATOR_ARTIFACTS)
        @test [x["name"] for x in payload["delta"]] == collect(M.VALIDATOR_ARTIFACTS)
        @test payload["staged_artifacts"] == collect(M.VALIDATOR_ARTIFACTS)
        before = validator_artifacts(root)
        validator_fixture_config(home, [("deny", "deny", "")])
        @test M.main(["add", "q", "--title=denied", "--root=$root", "--quiet"]) ==
            M.EXIT_ERR
        @test validator_artifacts(root) == before
    finally
        saved === nothing ? delete!(ENV, "GROVE_HOME") : (ENV["GROVE_HOME"] = saved)
        rm(home; recursive=true, force=true)
        rm(root; recursive=true, force=true)
    end
end

@testset "Validators: gate audit journal mutation is validated and atomic" begin
    saved = get(ENV, "GROVE_HOME", nothing)
    home = mktempdir()
    root = mktempdir()
    try
        ENV["GROVE_HOME"] = home
        @test M.main(["init", "--root=$root", "--quiet"]) == M.EXIT_OK
        before = validator_artifacts(root)
        validator_fixture_config(home, [("gate", "deny-gate", "")])
        output_path, output_stream = mktemp()
        close(output_stream)
        code = open(output_path, "w") do output
            redirect_stdout(output) do
                M.main(["gate", "--root=$root", "--json", "--quiet"])
            end
        end
        @test code == M.EXIT_ERR
        denial = JSON.parse(read(output_path, String))
        rm(output_path; force=true)
        @test denial["data"]["validators"][1]["details"][1]["issue"] ==
            "gate audit finding"
        @test validator_artifacts(root) == before
    finally
        saved === nothing ? delete!(ENV, "GROVE_HOME") : (ENV["GROVE_HOME"] = saved)
        rm(home; recursive=true, force=true)
        rm(root; recursive=true, force=true)
    end
end

@testset "Validators: result version is exact and supported" begin
    config = M.ValidatorConfig("version", ["validator"], 1_000, 1_000, 1_000, 1_000)
    allow = Vector{UInt8}(codeunits("{\"version\":1,\"decision\":\"allow\",\"diagnostics\":[]}"))
    @test M.validator_result(config, allow) === nothing
    for invalid in [
        "{\"decision\":\"allow\",\"diagnostics\":[]}",
        "{\"version\":1,\"version\":1,\"decision\":\"allow\",\"diagnostics\":[]}",
        "{\"version\":\"1\",\"decision\":\"allow\",\"diagnostics\":[]}",
        "{\"version\":1.0,\"decision\":\"allow\",\"diagnostics\":[]}",
        "{\"version\":true,\"decision\":\"allow\",\"diagnostics\":[]}",
        "{\"version\":2,\"decision\":\"allow\",\"diagnostics\":[]}",
        "{\"protocol\":\"obsolete\",\"decision\":\"allow\",\"diagnostics\":[]}",
    ]
        @test_throws M.CliFailure M.validator_result(config,
            Vector{UInt8}(codeunits(invalid)))
    end
end

@testset "Validators: findings are structured and unbounded by count" begin
    config = M.ValidatorConfig("findings", ["validator"], 1_000, 262_144, 1_000, 1_000)
    legacy = Vector{UInt8}(codeunits(
        "{\"version\":1,\"decision\":\"deny\",\"diagnostics\":[{\"text\":\"legacy\"}]}"))
    @test_throws M.CliFailure M.validator_result(config, legacy)

    findings = join(["{\"issue\":\"finding-$index\"}" for index in 1:1_001], ",")
    bytes = Vector{UInt8}(codeunits(
        "{\"version\":1,\"decision\":\"deny\",\"diagnostics\":[$findings]}"))
    result = M.validator_result(config, bytes)
    @test length(result) == 1_001
    @test first(result).issue == "finding-1"
    @test last(result).issue == "finding-1001"

    invalid = Dict{String,Any}(
        "name" => "removed",
        "command" => ["validator"],
        "max_diagnostics" => 1_000,
    )
    @test_throws M.CliFailure M.parse_validator_config(invalid)
end

@testset "Validators: mutation findings are a positive multiset difference" begin
    saved = get(ENV, "GROVE_HOME", nothing)
    home = mktempdir()
    root = mktempdir()
    try
        ENV["GROVE_HOME"] = home
        @test M.main(["init", "--root=$root", "--quiet"]) == M.EXIT_OK
        @test M.main(["add", "q", "--title=POLICY_VIOLATION", "--root=$root", "--quiet"]) ==
            M.EXIT_OK
        validator_fixture_config(home, [("differential", "differential", "")])

        @test M.main(["add", "q", "--title=unrelated", "--root=$root", "--quiet"]) ==
            M.EXIT_OK

        output_path, output_stream = mktemp()
        close(output_stream)
        code = open(output_path, "w") do output
            redirect_stdout(output) do
                M.main(["validate", "--root=$root", "--json", "--quiet"])
            end
        end
        @test code == M.EXIT_INVARIANT
        report = JSON.parse(read(output_path, String))
        rm(output_path; force=true)
        @test report["data"]["validators"][1]["status"] == "deny"
        @test report["data"]["validators"][1]["details"] == Any[
            Dict("issue" => "policy violation", "details" => Dict("severity" => "low")),
        ]

        before_introduced = validator_artifacts(root)
        output_path, output_stream = mktemp()
        close(output_stream)
        code = open(output_path, "w") do output
            redirect_stdout(output) do
                M.main(["add", "q",
                    "--title=POLICY_VIOLATION POLICY_VIOLATION", "--root=$root",
                    "--json", "--quiet"])
            end
        end
        @test code == M.EXIT_ERR
        denial = JSON.parse(read(output_path, String))
        rm(output_path; force=true)
        @test denial["data"]["validators"] == Any[
            Dict(
                "name" => "differential",
                "status" => "deny",
                "details" => Any[
                    Dict(
                        "issue" => "policy violation",
                        "details" => Dict("severity" => "low"),
                    ),
                    Dict(
                        "issue" => "policy violation",
                        "details" => Dict("severity" => "low"),
                    ),
                ],
            ),
        ]
        @test denial["diagnostics"] == Any[
            Dict(
                "severity" => "error",
                "code" => "INVARIANT",
                "issue" => "external validator denied candidate",
            ),
        ]
        @test !occursin("diagnostic_000", JSON.json(denial))
        @test validator_artifacts(root) == before_introduced

        before_worsened = validator_artifacts(root)
        @test M.main(["set", "Q-01", "title=POLICY_WORSENED", "--root=$root", "--quiet"]) ==
            M.EXIT_ERR
        @test validator_artifacts(root) == before_worsened

        @test M.main(["set", "Q-01", "title=repaired", "--root=$root", "--quiet"]) ==
            M.EXIT_OK
        @test M.main(["validate", "--root=$root", "--quiet"]) == M.EXIT_OK
    finally
        saved === nothing ? delete!(ENV, "GROVE_HOME") : (ENV["GROVE_HOME"] = saved)
        rm(home; recursive=true, force=true)
        rm(root; recursive=true, force=true)
    end
end

@testset "Validators: full state ordering and failures" begin
    saved = get(ENV, "GROVE_HOME", nothing)
    home = mktempdir()
    root = mktempdir()
    first = joinpath(home, "first.json")
    third = joinpath(home, "third.json")
    try
        ENV["GROVE_HOME"] = home
        @test M.main(["init", "--root=$root", "--quiet"]) == M.EXIT_OK
        before = validator_artifacts(root)
        validator_fixture_config(home, [
            ("first", "deny", first),
            ("second", "fail", ""),
            ("third", "allow", third),
        ])
        output_path, output_stream = mktemp()
        close(output_stream)
        code = open(output_path, "w") do output
            redirect_stdout(output) do
                M.main(["validate", "--root=$root", "--json", "--quiet"])
            end
        end
        @test code == M.EXIT_ERR
        payload = JSON.parse(read(output_path, String))
        rm(output_path; force=true)
        @test payload["version"] == 1
        @test payload["command"] == "validate"
        @test payload["exitCode"] == M.EXIT_ERR
        @test [entry["status"] for entry in payload["data"]["validators"]] ==
            ["deny", "error", "allow"]
        @test payload["data"]["validators"][1]["details"][1]["issue"] == "policy violation"
        @test length(payload["diagnostics"]) == 1
        @test payload["diagnostics"][1]["code"] == "SYSTEM"
        @test isfile(first)
        @test isfile(third)
        @test validator_artifacts(root) == before
        validator_fixture_config(home, [("malformed", "malformed", "")])
        @test M.main(["add", "q", "--title=blocked", "--root=$root", "--quiet"]) ==
            M.EXIT_ERR
        @test validator_artifacts(root) == before
        write(joinpath(home, "validators.toml"), "[[validators]\n")
        @test M.main(["validate", "--root=$root", "--quiet"]) == M.EXIT_ERR
        @test validator_artifacts(root) == before
    finally
        saved === nothing ? delete!(ENV, "GROVE_HOME") : (ENV["GROVE_HOME"] = saved)
        rm(home; recursive=true, force=true)
        rm(root; recursive=true, force=true)
    end
end

@testset "Validators: canonical shared request fixture" begin
    fixture_path = joinpath(@__DIR__, "..", "conformance", "fixtures",
        "canonical-validator-request.json")
    expected = read(fixture_path, String)
    fixture = JSON.parse(expected)
    artifacts = Dict{String,Union{Nothing,Vector{UInt8}}}()
    for artifact in fixture["before"]
        artifacts[artifact["name"]] = artifact["present"] ?
            UInt8.(artifact["bytes"]) : nothing
    end
    root = mktempdir()
    try
        request = M.validator_request("render", root, artifacts, artifacts)
        normalized = replace(request, JSON.json(abspath(root)) => JSON.json("<root>"))
        @test normalized == expected
    finally
        rm(root; recursive=true, force=true)
    end
end
