read(stdin, String)
mode = ARGS[1]
if mode == "allow"
    print("{\"version\":1,\"decision\":\"allow\",\"diagnostics\":[]}")
elseif mode == "deny"
    print("{\"version\":1,\"decision\":\"deny\",\"diagnostics\":[{\"text\":\"policy violation\"}]}")
elseif mode == "malformed"
    print("{")
end
