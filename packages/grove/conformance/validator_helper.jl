read(stdin, String)
mode = ARGS[1]
if mode == "allow"
    print("{\"protocol\":\"grove-candidate-validation-v1\",\"decision\":\"allow\",\"diagnostics\":[]}")
elseif mode == "deny"
    print("{\"protocol\":\"grove-candidate-validation-v1\",\"decision\":\"deny\",\"diagnostics\":[{\"text\":\"policy violation\"}]}")
elseif mode == "malformed"
    print("{")
end
