//! Both translations are ordinary format! invocations. rustc checks arguments,
//! formatting and captures at the call site. No parsing or guessing at runtime.
use proc_macro::{Delimiter, Group, Ident, Literal, Punct, Spacing, Span, TokenStream, TokenTree};
use std::collections::HashMap;
use std::sync::LazyLock;

static EN: LazyLock<HashMap<String, String>> = LazyLock::new(|| {
    serde_json::from_str(include_str!(concat!(env!("OUT_DIR"), "/en.json")))
        .expect("invalid UI catalog")
});

fn formatted(fmt: Literal, args: TokenStream) -> TokenTree {
    let mut params = TokenStream::from(TokenTree::Literal(fmt));
    params.extend(args);
    let call = [
        TokenTree::Ident(Ident::new("format", Span::call_site())),
        TokenTree::Punct(Punct::new('!', Spacing::Alone)),
        TokenTree::Group(Group::new(Delimiter::Parenthesis, params)),
    ];
    TokenTree::Group(Group::new(Delimiter::Brace, call.into_iter().collect()))
}

/// The first argument is a simple string literal. Placeholders and all other
/// arguments remain Rust tokens, including arbitrary user-supplied values.
#[proc_macro]
pub fn tf(input: TokenStream) -> TokenStream {
    let mut tokens = input.into_iter();
    let Some(TokenTree::Literal(source)) = tokens.next() else {
        return "compile_error!(\"tf! expects a literal UI template\")"
            .parse()
            .unwrap();
    };
    let key: String = serde_json::from_str(&source.to_string())
        .expect("use a regular string literal with JSON-compatible escapes in tf!");
    let value = EN
        .get(&key)
        .unwrap_or_else(|| panic!("missing translation for {key:?}"));
    let mut translated = Literal::string(value);
    translated.set_span(source.span());
    let args: TokenStream = tokens.collect();
    let mut result: TokenStream = "if crate::i18n::english()".parse().unwrap();
    result.extend([
        formatted(translated, args.clone()),
        TokenTree::Ident(Ident::new("else", Span::call_site())),
        formatted(source, args),
    ]);
    result
}
