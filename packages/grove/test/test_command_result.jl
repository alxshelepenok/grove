function parse_command_value(value)::grove.CommandValue
    kind = value["kind"]
    kind == "null" && return grove.CommandNull()
    kind == "bool" && return grove.CommandBool(value["value"])
    kind == "integer" && return grove.CommandInteger(value["value"])
    kind == "float" && return grove.CommandFloat(value["value"])
    kind == "string" && return grove.CommandString(value["value"])
    if kind == "list"
        return grove.CommandList(grove.CommandValue[parse_command_value(v) for v in value["values"]])
    end
    if kind == "dictionary"
        entries = Pair{String,grove.CommandValue}[
            String(entry[1]) => parse_command_value(entry[2]) for entry in value["entries"]
        ]
        return grove.command_dictionary(entries)
    end
    error("unknown fixture value kind $kind")
end

function parse_result_diagnostic(value)::grove.Diagnostic
    details = Pair{String,String}[
        String(entry[1]) => String(entry[2]) for entry in value["details"]
    ]
    grove.diagnostic(
        value["severity"],
        grove.DiagCode(value["code"]),
        value["issue"],
        details,
    )
end

@testset "shared command result renderer fixtures" begin
    fixture_path = joinpath(
        @__DIR__,
        "..",
        "conformance",
        "fixtures",
        "result-renderers.json",
    )
    fixtures = JSON.parsefile(fixture_path)
    for case in fixtures["cases"]
        diagnostics = grove.Diagnostic[
            parse_result_diagnostic(value) for value in case["diagnostics"]
        ]
        result = grove.CommandResult(
            case["command"],
            case["exitCode"],
            parse_command_value(case["data"]),
            diagnostics,
        )
        @test grove.render_result(result, grove.JsonResultRenderer()) == case["json"]
        @test grove.render_result(result, grove.NestedTextResultRenderer()) == case["nestedText"]
    end
end

@testset "command result model rejects invalid trees" begin
    duplicate = grove.command_dictionary(Pair{String,grove.CommandValue}[
        "key" => grove.CommandNull(),
        "key" => grove.CommandNull(),
    ])
    @test_throws ArgumentError grove.CommandResult("show", 0, duplicate)

    non_finite = grove.command_dictionary(Pair{String,grove.CommandValue}[
        "value" => grove.CommandFloat(Inf),
    ])
    @test_throws ArgumentError grove.CommandResult("show", 0, non_finite)
    @test_throws ArgumentError grove.CommandResult("show", 0, grove.CommandBool(true))
end
