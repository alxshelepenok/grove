function validator_fixture_config(home::AbstractString, entries)
    helper = joinpath(@__DIR__, "fixtures", "validator_helper.jl")
    julia = joinpath(Sys.BINDIR, Base.julia_exename())
    io = IOBuffer()
    for (name, mode, capture) in entries
        println(io, "[[validators]]")
        println(io, "name = ", repr(name))
        command = isempty(capture) ? [julia, "--startup-file=no", helper, mode] :
            [julia, "--startup-file=no", helper, mode, capture]
        println(io, "command = ", repr(command))
    end
    write(joinpath(home, "validators.toml"), String(take!(io)))
end

function validator_artifacts(root::AbstractString)
    dir = joinpath(root, ".grove")
    [isfile(joinpath(dir, name)) ? read(joinpath(dir, name)) : nothing
     for name in M.VALIDATOR_ARTIFACTS]
end

@testset "validators: candidate allow deny and canonical request" begin
    saved = get(ENV, "GROVE_HOME", nothing)
    home = mktempdir()
    root = mktempdir()
    capture = joinpath(home, "request.json")
    try
        ENV["GROVE_HOME"] = home
        @test M.main(["init", "--root=$root", "--quiet"]) == M.EXIT_OK
        validator_fixture_config(home, [("capture", "allow", capture)])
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

@testset "validators: verdict version is exact and supported" begin
    config = M.ValidatorConfig("version", ["validator"], 1_000, 1_000, 1_000, 10, 1_000)
    allow = Vector{UInt8}(codeunits("{\"version\":1,\"decision\":\"allow\",\"diagnostics\":[]}"))
    @test M.validator_verdict(config, allow) === nothing
    for invalid in [
        "{\"decision\":\"allow\",\"diagnostics\":[]}",
        "{\"version\":1,\"version\":1,\"decision\":\"allow\",\"diagnostics\":[]}",
        "{\"version\":\"1\",\"decision\":\"allow\",\"diagnostics\":[]}",
        "{\"version\":1.0,\"decision\":\"allow\",\"diagnostics\":[]}",
        "{\"version\":true,\"decision\":\"allow\",\"diagnostics\":[]}",
        "{\"version\":2,\"decision\":\"allow\",\"diagnostics\":[]}",
        "{\"protocol\":\"obsolete\",\"decision\":\"allow\",\"diagnostics\":[]}",
    ]
        @test_throws M.CliFailure M.validator_verdict(config,
            Vector{UInt8}(codeunits(invalid)))
    end
end

@testset "validators: full state ordering and failures" begin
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
        @test M.main(["validate", "--root=$root", "--quiet"]) == M.EXIT_ERR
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

@testset "validators: canonical shared request fixture" begin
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
