function capture_mutation(args::Vector{String})
    out_path, out_io = mktemp()
    err_path, err_io = mktemp()
    close(out_io)
    close(err_io)
    rc = open(out_path, "w") do out
        open(err_path, "w") do err
            redirect_stdout(out) do
                redirect_stderr(err) do
                    M.main(args)
                end
            end
        end
    end
    result = rc, read(out_path, String), read(err_path, String)
    rm(out_path; force=true)
    rm(err_path; force=true)
    result
end

@testset "mutation commands use canonical text and json envelopes" begin
    text_root = mktempdir()
    json_root = mktempdir()
    try
        rc, out, err = capture_mutation(["init", "--root=$text_root"])
        @test rc == 0
        @test isempty(err)
        @test occursin("Code: OPERATIONAL", out)

        rc, out, err = capture_mutation(["init", "--root=$json_root", "--json"])
        @test rc == 0
        @test isempty(err)
        result = JSON.parse(out)
        @test result["command"] == "init"
        @test result["exitCode"] == 0
        @test result["data"] === nothing
        @test result["diagnostics"][1]["code"] == "OPERATIONAL"

        for command in ["render", "repair"]
            extra = command == "repair" ? ["--confirm"] : String[]
            rc, out, err = capture_mutation([command, extra..., "--root=$text_root"])
            @test rc == 0
            @test isempty(err)
            @test isempty(out) || occursin("Code: OPERATIONAL", out)

            rc, out, err = capture_mutation([command, extra..., "--root=$json_root", "--json"])
            @test rc == 0
            @test isempty(err)
            result = JSON.parse(out)
            @test result["command"] == command
            @test result["exitCode"] == 0
            @test result["data"] === nothing
        end

        commands = [
            "add", "set", "field", "link", "unlink", "evidence", "fitness",
            "archive", "distill", "undo", "renumber", "resume", "handoff",
            "revert", "revalidate", "glossary", "promote",
        ]
        for command in commands
            rc, out, err = capture_mutation([command, "--root=$text_root"])
            @test rc != 0
            @test isempty(err)
            @test startswith(out, "Diagnostics:")
            @test occursin("Severity: error", out)

            rc, out, err = capture_mutation([command, "--root=$json_root", "--json"])
            @test rc != 0
            @test isempty(err)
            result = JSON.parse(out)
            @test result["version"] == 1
            @test result["command"] == command
            @test result["exitCode"] == rc
            @test result["data"] === nothing
            @test length(result["diagnostics"]) == 1
        end
    finally
        rm(text_root; recursive=true, force=true)
        rm(json_root; recursive=true, force=true)
    end
end
