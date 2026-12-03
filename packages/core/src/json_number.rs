pub fn julia_float_repr(x: f64) -> String {
    if x.is_nan() || x.is_infinite() {
        return "null".to_string();
    }
    if x == 0.0 {
        return if x.is_sign_negative() { "-0.0" } else { "0.0" }.to_string();
    }
    let sci = format!("{:e}", x);
    let (mant, exp_s) = sci.split_once('e').expect("lowerexp has e");
    let exp: i32 = exp_s.parse().expect("lowerexp exp");
    let neg = mant.starts_with('-');
    let mant = mant.trim_start_matches('-');
    let digits: String = mant.chars().filter(|c| *c != '.').collect();
    let dlen = digits.len() as i32;
    let point = exp + 1;
    let mut s = String::new();
    if neg {
        s.push('-');
    }
    if !(-3..=6).contains(&point) {
        s.push(digits.as_bytes()[0] as char);
        s.push('.');
        if dlen == 1 {
            s.push('0');
        } else {
            s.push_str(&digits[1..]);
        }
        s.push('e');
        s.push_str(&(point - 1).to_string());
    } else if point <= 0 {
        s.push_str("0.");
        for _ in 0..(-point) {
            s.push('0');
        }
        s.push_str(&digits);
    } else if point >= dlen {
        s.push_str(&digits);
        for _ in 0..(point - dlen) {
            s.push('0');
        }
        s.push_str(".0");
    } else {
        s.push_str(&digits[..point as usize]);
        s.push('.');
        s.push_str(&digits[point as usize..]);
    }
    s
}

pub fn julia_round_digits2(x: f64) -> f64 {
    (x * 100.0).round_ties_even() / 100.0
}

pub fn julia_num_repr(x: f64) -> String {
    julia_float_repr(julia_round_digits2(x))
}
