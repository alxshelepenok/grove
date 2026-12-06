@testset "cli: removed commands use the unknown command contract" begin
    for command in ("skill", "specification", "graph")
        rc, out, err = capture_cli(() -> M.main([command, "--quiet"]))
        @test rc == M.EXIT_ERR
        @test isempty(out)
        @test startswith(err, "error INTERFACE unknown command $command\n")
        @test occursin("grove (graph-driven reasoning over verified evidence)", err)
    end
end
