//! Relocate Rust modules by token spans, preserving literals, comments and layout.
#![forbid(unsafe_code)]
use proc_macro2::{Delimiter, TokenStream, TokenTree};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    io::{self, Read},
    ops::Range,
};

#[derive(Deserialize)]
struct Request {
    namespace: String,
    aliases: BTreeMap<String, String>,
    files: BTreeMap<String, String>,
}
#[derive(Serialize)]
struct Response {
    files: BTreeMap<String, String>,
}
struct Edit {
    range: Range<usize>,
    replacement: String,
}
struct Rewriter<'a> {
    request: &'a Request,
}
fn ident(token: Option<&TokenTree>, name: &str) -> bool {
    matches!(token, Some(TokenTree::Ident(value)) if value == name)
}
fn punct(token: Option<&TokenTree>, ch: char) -> bool {
    matches!(token, Some(TokenTree::Punct(value)) if value.as_char() == ch)
}
fn export_attribute(group: &proc_macro2::Group) -> bool {
    let tokens: Vec<_> = group.stream().into_iter().collect();
    if tokens.len() == 1 && ident(tokens.first(), "no_mangle") {
        return true;
    }
    if tokens.len() == 2
        && ident(tokens.first(), "unsafe")
        && let TokenTree::Group(inner) = &tokens[1]
    {
        return export_attribute(inner);
    }
    false
}
impl Rewriter<'_> {
    fn visit(&self, stream: TokenStream, edits: &mut Vec<Edit>) {
        let tokens: Vec<_> = stream.into_iter().collect();
        let mut index = 0;
        while index < tokens.len() {
            let token = &tokens[index];
            if punct(Some(token), '#')
                && let Some(TokenTree::Group(group)) = tokens.get(index + 1)
                && group.delimiter() == Delimiter::Bracket
                && export_attribute(group)
            {
                edits.push(Edit {
                    range: token.span().byte_range().start..group.span().byte_range().end,
                    replacement: String::new(),
                });
                index += 2;
                continue;
            }
            if let TokenTree::Ident(name) = token {
                // Only a path root is relocated, not a same-named nested module.
                let root = index < 2
                    || !(punct(tokens.get(index - 1), ':') && punct(tokens.get(index - 2), ':'));
                if root && punct(tokens.get(index + 1), ':') && punct(tokens.get(index + 2), ':') {
                    let name = name.to_string();
                    let replacement = if name == "crate" {
                        Some(format!("crate::engine::{}", self.request.namespace))
                    } else {
                        self.request.aliases.get(&name).map(|target| {
                            if target.starts_with("crate::") {
                                target.clone()
                            } else {
                                format!("crate::engine::{target}")
                            }
                        })
                    };
                    if let Some(replacement) = replacement {
                        edits.push(Edit {
                            range: token.span().byte_range(),
                            replacement,
                        });
                    }
                }
            }
            if let TokenTree::Group(group) = token {
                self.visit(group.stream(), edits);
            }
            index += 1;
        }
    }
    fn rewrite(&self, source: &str) -> Result<String, String> {
        let tokens = source.parse::<TokenStream>().map_err(|e| e.to_string())?;
        let mut edits = Vec::new();
        self.visit(tokens, &mut edits);
        edits.sort_by_key(|edit| edit.range.start);
        let mut result = String::with_capacity(source.len());
        let mut cursor = 0;
        for mut edit in edits {
            if edit.replacement.is_empty() {
                // Drop the whole attribute line when it contains no other content.
                // Leaving a blank line would detach adjacent documentation/attributes.
                let start = source[..edit.range.start].rfind('\n').map_or(0, |i| i + 1);
                let end = source[edit.range.end..]
                    .find('\n')
                    .map(|i| edit.range.end + i);
                if let Some(end) = end
                    && source[start..edit.range.start].trim().is_empty()
                    && source[edit.range.end..end].trim().is_empty()
                {
                    edit.range = start..end + 1;
                }
            }

            if edit.range.start < cursor {
                return Err("overlapping source rewrites".into());
            }
            result.push_str(
                source
                    .get(cursor..edit.range.start)
                    .ok_or("invalid source span")?,
            );
            result.push_str(&edit.replacement);
            cursor = edit.range.end;
        }
        result.push_str(source.get(cursor..).ok_or("invalid final source span")?);
        Ok(result)
    }
}
fn transform(request: &Request) -> Result<Response, String> {
    let rewriter = Rewriter { request };
    let mut files = BTreeMap::new();
    for (path, source) in &request.files {
        files.insert(
            path.clone(),
            rewriter
                .rewrite(source)
                .map_err(|e| format!("{path}: {e}"))?,
        );
    }
    Ok(Response { files })
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut input = String::new();
    io::stdin().read_to_string(&mut input)?;
    let request = serde_json::from_str(&input)?;
    let result = transform(&request).map_err(io::Error::other)?;
    serde_json::to_writer(io::stdout(), &result)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn run(source: &str) -> Response {
        transform(&Request {
            namespace: "scanner".into(),
            aliases: BTreeMap::from([("decoder".into(), "shared".into())]),
            files: BTreeMap::from([("lib.rs".into(), source.into())]),
        })
        .unwrap()
    }
    #[test]
    fn preserves_literals_comments_and_unicode_spans() {
        let input = "// café crate::x feature=\"bad\"\n/* outer /* crate::nested */ decoder::thing */\nconst DOC: &str = r#\"crate::x #[no_mangle] feature=\"no\"\"#;\nconst CH: char = 'é';\nfn f<'a>() { crate::scan(); decoder::read(); nested::decoder::stay(); }\n";
        let output = run(input);
        assert_eq!(
            output.files["lib.rs"],
            input.replace(
                "{ crate::scan(); decoder::read();",
                "{ crate::engine::scanner::scan(); crate::engine::shared::read();"
            )
        );
    }
    #[test]
    fn removes_only_real_export_attributes_and_keeps_use_trees() {
        let output = run(
            "#[no_mangle] pub extern \"C\" fn f() {}\n#[unsafe(no_mangle)] fn g() {}\nuse {crate::a, decoder::{b,c}};",
        );
        assert_eq!(
            output.files["lib.rs"],
            " pub extern \"C\" fn f() {}\n fn g() {}\nuse {crate::engine::scanner::a, crate::engine::shared::{b,c}};"
        );
    }
    #[test]
    fn removing_exports_preserves_adjacent_documentation() {
        let input =
            "/// Function.\n    #[no_mangle]\nfn f() {}\n#[no_mangle] // keep comment\nfn g() {}";
        assert_eq!(
            run(input).files["lib.rs"],
            "/// Function.\nfn f() {}\n // keep comment\nfn g() {}"
        );
    }
    #[test]
    fn reports_invalid_input_with_filename() {
        let request = Request {
            namespace: "x".into(),
            aliases: BTreeMap::new(),
            files: BTreeMap::from([("broken.rs".into(), "fn {".into())]),
        };
        assert!(transform(&request).err().unwrap().contains("broken.rs"));
    }
}
