import Pkg
Pkg.activate(normpath(joinpath(@__DIR__, "..")); io=devnull)

using grove
using JSON

const G = grove
const VALIDATOR_FIXTURE_TIMEOUT_MS = 60_000

function validator_config(helper::String, capture::String)::String
    julia = joinpath(Sys.BINDIR, Base.julia_exename())
    project = normpath(joinpath(@__DIR__, ".."))
    "[[validators]]\nname = \"capture\"\ncommand = " *
        repr([julia, "--startup-file=no", "--project=$project", helper, "allow", capture]) *
        "\ntimeout_ms = $(VALIDATOR_FIXTURE_TIMEOUT_MS)\n"
end

function materialize_fixture(root::String, fixture)::Nothing
    dir = joinpath(root, ".grove")
    mkpath(dir)
    for artifact in fixture["before"]
        artifact["present"] || continue
        write(joinpath(dir, artifact["name"]), UInt8.(artifact["bytes"]))
    end
    nothing
end

function normalized_request(path::String, root::String)::String
    replace(read(path, String), JSON.json(abspath(root)) => JSON.json("<root>"))
end

function main(args)::Int
    length(args) == 1 || error("expected the Rust grove executable path")
    rust = abspath(args[1])
    isfile(rust) || error("Rust grove executable is absent at $rust")
    fixture_path = joinpath(@__DIR__, "fixtures", "canonical-validator-request.json")
    expected = read(fixture_path, String)
    fixture = JSON.parse(expected)
    root = mktempdir()
    home = mktempdir()
    helper = joinpath(@__DIR__, "..", "test", "fixtures", "validator_helper.jl")
    julia_capture = joinpath(home, "julia-request.json")
    rust_capture = joinpath(home, "rust-request.json")
    saved = get(ENV, "GROVE_HOME", nothing)
    try
        ENV["GROVE_HOME"] = home
        materialize_fixture(root, fixture)
        write(joinpath(home, "validators.toml"), validator_config(helper, julia_capture))
        G.main(["render", "--root=$root", "--quiet"]) == G.EXIT_OK ||
            error("Julia render failed")
        write(joinpath(home, "validators.toml"), validator_config(helper, rust_capture))
        process = run(ignorestatus(`$rust render --root=$root --quiet`))
        process.exitcode == 0 || error("Rust render failed with exit $(process.exitcode)")
        julia_request = normalized_request(julia_capture, root)
        rust_request = normalized_request(rust_capture, root)
        julia_request == expected || error("Julia request differs from canonical fixture")
        rust_request == expected || error("Rust request differs from canonical fixture")
        julia_request == rust_request || error("Rust and Julia requests differ")
        println("canonical validator request: Rust and Julia byte-identical")
        return 0
    finally
        saved === nothing ? delete!(ENV, "GROVE_HOME") : (ENV["GROVE_HOME"] = saved)
        rm(root; recursive=true, force=true)
        rm(home; recursive=true, force=true)
    end
end

exit(main(ARGS))
