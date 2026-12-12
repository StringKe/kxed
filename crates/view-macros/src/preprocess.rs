use proc_macro2::{Delimiter, Group, Ident, Punct, Spacing, TokenStream, TokenTree};

/// Span-preserving token preprocessor for `rstml 0.13.1`.
///
/// `rstml 0.13.1` natively parses `on:click`, `x-on:click.prevent`, `data-testid`, `aria-label`,
/// `slot:header`, and `{..attrs}`, but:
/// 1. Rejects attribute keys starting with `@` (e.g. `@click.prevent="..."`) or `:` (`:class="..."`).
/// 2. Silently swallows bare `..attrs` after a value attribute (`class="box" ..attrs`) into a single
///    `syn::Expr::Range` (`"box"..attrs`), or rejects leading `<div ..attrs>`.
///
/// This pass ONLY inspects tokens inside HTML open tags (`<tag ...>`), rewriting:
/// - `@ident(.mod)*` -> `__kx_at__:ident(.mod)*`
/// - standalone `:ident(.mod)*` (not immediately after an Ident/Punct) -> `__kx_colon__:ident(.mod)*`
/// - bare `..expr` -> `{ ..expr }`
///
/// All Rust expressions inside `{ ... }`, `( ... )`, `[ ... ]` remain untouched.
pub fn preprocess_tokens(input: TokenStream) -> TokenStream {
    let tokens: Vec<TokenTree> = input.into_iter().collect();
    let mut out = Vec::with_capacity(tokens.len());
    let mut i = 0;

    while i < tokens.len() {
        if is_punct(&tokens[i], '<')
            && let Some(TokenTree::Ident(_)) = tokens.get(i + 1)
        {
                out.push(tokens[i].clone());
                i += 1;

                // Copy tag name (`div`, `ui::Card`, `my-element`, `slot:header`)
                while i < tokens.len() {
                    if is_punct(&tokens[i], '>') || is_punct(&tokens[i], '/') {
                        break;
                    }
                    out.push(tokens[i].clone());
                    i += 1;
                    if i < tokens.len() && is_punct(&tokens[i], ':') {
                        if i + 1 < tokens.len() && is_punct(&tokens[i + 1], ':') {
                            out.push(tokens[i].clone());
                            out.push(tokens[i + 1].clone());
                            i += 2;
                            continue;
                        } else if matches!(tokens.get(i + 1), Some(TokenTree::Ident(_)))
                            && tokens[i - 1].span().end() == tokens[i].span().start()
                        {
                            out.push(tokens[i].clone());
                            i += 1;
                            continue;
                        }
                    }
                    if i < tokens.len()
                        && is_punct(&tokens[i], '-')
                        && matches!(tokens.get(i + 1), Some(TokenTree::Ident(_)))
                    {
                        out.push(tokens[i].clone());
                        i += 1;
                        continue;
                    }
                    break;
                }

                // Optional generic arguments `<Table<Row> ...>`
                if i < tokens.len() && is_punct(&tokens[i], '<') {
                    let mut depth = 0usize;
                    while i < tokens.len() {
                        if is_punct(&tokens[i], '<') {
                            depth += 1;
                        } else if is_punct(&tokens[i], '>') {
                            depth = depth.saturating_sub(1);
                            out.push(tokens[i].clone());
                            i += 1;
                            if depth == 0 {
                                break;
                            }
                            continue;
                        }
                        out.push(tokens[i].clone());
                        i += 1;
                    }
                }

                // Attribute list inside `<tag ...>`
                while i < tokens.len() {
                    if is_punct(&tokens[i], '>') {
                        out.push(tokens[i].clone());
                        i += 1;
                        break;
                    }
                    if is_punct(&tokens[i], '/')
                        && i + 1 < tokens.len()
                        && is_punct(&tokens[i + 1], '>')
                    {
                        out.push(tokens[i].clone());
                        out.push(tokens[i + 1].clone());
                        i += 2;
                        break;
                    }

                    // Rewrite `@ident` -> `__kx_at__:ident`
                    if is_punct(&tokens[i], '@')
                        && matches!(tokens.get(i + 1), Some(TokenTree::Ident(_)))
                    {
                        let span = tokens[i].span();
                        out.push(TokenTree::Ident(Ident::new("__kx_at__", span)));
                        out.push(TokenTree::Punct(Punct::new(':', Spacing::Joint)));
                        i += 1;
                        continue;
                    }

                    // Rewrite standalone `:ident` -> `__kx_colon__:ident`
                    if is_punct(&tokens[i], ':')
                        && matches!(tokens.get(i + 1), Some(TokenTree::Ident(_)))
                        && !is_directly_after_ident_or_colon(out.last(), &tokens[i])
                    {
                        let span = tokens[i].span();
                        out.push(TokenTree::Ident(Ident::new("__kx_colon__", span)));
                        out.push(TokenTree::Punct(Punct::new(':', Spacing::Joint)));
                        i += 1;
                        continue;
                    }

                    // Rewrite bare `..expr` -> `{ ..expr }`
                    if is_punct(&tokens[i], '.')
                        && i + 1 < tokens.len()
                        && is_punct(&tokens[i + 1], '.')
                    {
                        let dot_span = tokens[i].span();
                        let mut spread_tokens = vec![tokens[i].clone(), tokens[i + 1].clone()];
                        i += 2;
                        while i < tokens.len() {
                            if is_punct(&tokens[i], '>')
                                || (is_punct(&tokens[i], '/')
                                    && i + 1 < tokens.len()
                                    && is_punct(&tokens[i + 1], '>'))
                            {
                                break;
                            }
                            if spread_tokens.len() > 2
                                && is_punct(&tokens[i], '.')
                                && is_punct_at(&tokens, i + 1, '.')
                            {
                                break;
                            }
                            if matches!(tokens[i], TokenTree::Ident(_))
                                && spread_tokens.len() > 2
                                && !matches!(
                                    spread_tokens.last(),
                                    Some(TokenTree::Punct(p))
                                        if p.as_char() == '.'
                                            || p.as_char() == ':'
                                            || p.as_char() == '&'
                                )
                            {
                                break;
                            }
                            if (is_punct(&tokens[i], '@') || is_punct(&tokens[i], ':'))
                                && !matches!(
                                    spread_tokens.last(),
                                    Some(TokenTree::Punct(p)) if p.as_char() == ':'
                                )
                            {
                                break;
                            }
                            spread_tokens.push(tokens[i].clone());
                            i += 1;
                        }
                        let mut group = Group::new(
                            Delimiter::Brace,
                            spread_tokens.into_iter().collect::<TokenStream>(),
                        );
                        group.set_span(dot_span);
                        out.push(TokenTree::Group(group));
                        continue;
                    }

                    // Copy attribute value after `=` without mangling `@` or `:` inside expressions
                    if is_punct(&tokens[i], '=') {
                        out.push(tokens[i].clone());
                        i += 1;
                        if i < tokens.len() {
                            if matches!(tokens[i], TokenTree::Literal(_) | TokenTree::Group(_)) {
                                out.push(tokens[i].clone());
                                i += 1;
                                continue;
                            }
                            let val_span = tokens[i].span();
                            let mut val_tokens = Vec::new();
                            let mut in_closure_params = false;
                            while i < tokens.len() {
                                if is_punct(&tokens[i], '>') {
                                    break;
                                }
                                if is_punct(&tokens[i], '/')
                                    && i + 1 < tokens.len()
                                    && is_punct(&tokens[i + 1], '>')
                                {
                                    break;
                                }
                                if is_punct(&tokens[i], '|') {
                                    in_closure_params = !in_closure_params;
                                }
                                if !in_closure_params
                                    && (is_punct(&tokens[i], '@')
                                        || (is_punct(&tokens[i], ':')
                                            && !is_punct_at(&tokens, i + 1, ':')
                                            && !is_punct_at(&tokens, i.wrapping_sub(1), ':')))
                                    && matches!(tokens.get(i + 1), Some(TokenTree::Ident(_)))
                                {
                                    break;
                                }
                                if !in_closure_params
                                    && matches!(tokens[i], TokenTree::Ident(_))
                                    && (is_punct_at(&tokens, i + 1, '=')
                                        || ((is_punct_at(&tokens, i + 1, '-')
                                            || (is_punct_at(&tokens, i + 1, ':')
                                                && !is_punct_at(&tokens, i + 2, ':')))
                                            && is_value_end_token(val_tokens.last())))
                                {
                                    break;
                                }
                                if !in_closure_params
                                    && is_punct(&tokens[i], '.')
                                    && is_punct_at(&tokens, i + 1, '.')
                                {
                                    break;
                                }
                                val_tokens.push(tokens[i].clone());
                                i += 1;
                            }
                            let followed_by_brace_or_spread = (is_punct_at(&tokens, i, '.')
                                && is_punct_at(&tokens, i + 1, '.'))
                                || matches!(
                                    tokens.get(i),
                                    Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Brace
                                );
                            if followed_by_brace_or_spread && !val_tokens.is_empty() {
                                let mut group = Group::new(
                                    Delimiter::Brace,
                                    val_tokens.into_iter().collect::<TokenStream>(),
                                );
                                group.set_span(val_span);
                                out.push(TokenTree::Group(group));
                            } else {
                                out.extend(val_tokens);
                            }
                        }
                        continue;
                    }

                    out.push(tokens[i].clone());
                    i += 1;
                }
                continue;
        }

        out.push(tokens[i].clone());
        i += 1;
    }

    out.into_iter().collect()
}

fn is_punct(tt: &TokenTree, ch: char) -> bool {
    matches!(tt, TokenTree::Punct(p) if p.as_char() == ch)
}

fn is_punct_at(tokens: &[TokenTree], idx: usize, ch: char) -> bool {
    tokens.get(idx).is_some_and(|tt| is_punct(tt, ch))
}

fn is_directly_after_ident_or_colon(prev: Option<&TokenTree>, cur: &TokenTree) -> bool {
    let Some(prev) = prev else {
        return false;
    };
    let is_ident_or_colon = matches!(prev, TokenTree::Ident(_)) || is_punct(prev, ':');
    is_ident_or_colon && prev.span().end() == cur.span().start()
}

fn is_value_end_token(prev: Option<&TokenTree>) -> bool {
    match prev {
        Some(TokenTree::Literal(_) | TokenTree::Group(_)) => true,
        Some(TokenTree::Ident(id)) => !matches!(
            id.to_string().as_str(),
            "as" | "async"
                | "await"
                | "const"
                | "dyn"
                | "else"
                | "for"
                | "if"
                | "impl"
                | "in"
                | "let"
                | "loop"
                | "match"
                | "move"
                | "mut"
                | "ref"
                | "return"
                | "unsafe"
                | "while"
        ),
        _ => false,
    }
}

pub fn decode_prefixed_attr(raw: &str) -> (&'static str, String) {
    if let Some(rest) = raw.strip_prefix("__kx_at__:") {
        ("alpine-on", format!("@{rest}"))
    } else if let Some(rest) = raw.strip_prefix("__kx_colon__:") {
        ("alpine-bind", format!(":{rest}"))
    } else {
        ("normal", raw.to_string())
    }
}
