pub fn descriptions(rules: &str) -> impl Iterator<Item = (String, &str)> {
    let mut section = "";
    rules.lines().filter_map(move |line| {
        let (key, rest) = line.trim().split_once(char::is_whitespace)?;
        let rest = rest.trim();
        match (key, section) {
            ("!", _) => {
                section = rest;
                None
            }
            (_, "layout") => Some((key.to_owned(), rest)),
            (_, "variant") => {
                let (base, label) = rest.split_once(": ")?;
                Some((format!("{base}({key})"), label))
            }
            _ => None,
        }
    })
}
