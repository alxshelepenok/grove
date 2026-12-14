using JSON

request = read(stdin, String)
mode = ARGS[1]
length(ARGS) > 1 && write(ARGS[2], request)

function state_lock(payload, collection)
    artifact = only(filter(entry -> entry["name"] == "state.lock", payload[collection]))
    artifact["bytes"] === nothing ? "" : String(UInt8.(artifact["bytes"]))
end

function policy_findings(state)
    findings = Any[]
    for _ in 1:length(findall("POLICY_VIOLATION", state))
        push!(findings, Dict("issue" => "policy violation", "details" => Dict("severity" => "low")))
    end
    for _ in 1:length(findall("POLICY_WORSENED", state))
        push!(findings, Dict("issue" => "policy violation", "details" => Dict("severity" => "high")))
    end
    findings
end

function introduced_findings(payload)
    candidate = policy_findings(state_lock(payload, "candidate"))
    get(payload["intent"], "mode", "") == "full-state" && return candidate
    before = policy_findings(state_lock(payload, "before"))
    filter(candidate) do finding
        index = findfirst(==(finding), before)
        index === nothing && return true
        deleteat!(before, index)
        false
    end
end

if mode == "differential"
    findings = introduced_findings(JSON.parse(request))
    decision = isempty(findings) ? "allow" : "deny"
    print(JSON.json(Dict("version" => 1, "decision" => decision, "diagnostics" => findings)))
elseif mode == "allow"
    print("{\"version\":1,\"decision\":\"allow\",\"diagnostics\":[]}")
elseif mode == "deny"
    print("{\"version\":1,\"decision\":\"deny\",\"diagnostics\":[{\"issue\":\"policy violation\"}]}")
elseif mode == "deny-gate"
    payload = JSON.parse(request)
    if payload["intent"]["command"] == "gate"
        print("{\"version\":1,\"decision\":\"deny\",\"diagnostics\":[{\"issue\":\"gate audit finding\"}]}")
    else
        print("{\"version\":1,\"decision\":\"allow\",\"diagnostics\":[]}")
    end
elseif mode == "malformed"
    print("{")
elseif mode == "fail"
    exit(7)
end
