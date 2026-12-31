//! The features of a word are one line of CSV.

/// The fields, as fugashi gives them (Python's `csv.reader`): a field in quotes
/// may hold commas, and quotes when doubled. A quote inside a bare field stays.
pub fn split(line: &str) -> Vec<String> {
    if !line.contains('"') {
        return line.split(',').map(str::to_owned).collect();
    }
    let mut fields = Vec::new();
    let mut field = String::new();
    let (mut quoted, mut fresh) = (false, true);
    let mut rest = line.chars().peekable();
    while let Some(c) = rest.next() {
        match c {
            '"' if quoted => {
                if rest.next_if_eq(&'"').is_some() {
                    field.push('"');
                } else {
                    quoted = false;
                }
            }
            '"' if fresh => quoted = true,
            ',' if !quoted => {
                fields.push(std::mem::take(&mut field));
                fresh = true;
                continue;
            }
            _ => field.push(c),
        }
        fresh = false;
    }
    fields.push(field);
    fields
}
