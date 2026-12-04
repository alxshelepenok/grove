request = read(stdin, String)
mode = ARGS[1]
length(ARGS) > 1 && write(ARGS[2], request)
if mode == "allow"
    print("{\"protocol\":\"grove-candidate-validation-v1\",\"decision\":\"allow\",\"diagnostics\":[]}")
elseif mode == "deny"
    print("{\"protocol\":\"grove-candidate-validation-v1\",\"decision\":\"deny\",\"diagnostics\":[{\"text\":\"policy violation\"}]}")
elseif mode == "malformed"
    print("{")
elseif mode == "fail"
    exit(7)
end
