use kxed_core::command::Cell;
use kxed_core::ConfigRepository;
use serde_json::Value;

pub(super) const REDACTED: &str = "<redacted>";

/// 键名以这些词结尾时按 secret 处理，不论 section 有没有登记它：漏登记的代价是泄露，多遮的代价只是少看一个值。
const SENSITIVE_WORDS: [&str; 10] = [
    "password",
    "passwd",
    "pwd",
    "pass",
    "secret",
    "psk",
    "passphrase",
    "authorization",
    "bearer",
    "dsn",
];
/// 只说明编码的结尾词，判定时先去掉：`jwt_secret_base64`、`private_key_pem` 按 `jwt_secret`、`private_key` 看。
const ENCODING_WORDS: [&str; 4] = ["base64", "b64", "pem", "hex"];
/// 末两词的组合；`(key, base)` 对应 Rails 一类框架的主密钥命名 `secret_key_base`，`(previous, key)` 是轮换中的旧密钥。
const SENSITIVE_PAIRS: [(&str, &str); 18] = [
    ("token", "key"),
    ("totp", "key"),
    ("previous", "key"),
    ("protection", "key"),
    ("api", "key"),
    ("private", "key"),
    ("secret", "key"),
    ("access", "key"),
    ("signing", "key"),
    ("encryption", "key"),
    ("app", "key"),
    ("master", "key"),
    ("hmac", "key"),
    ("session", "key"),
    ("cookie", "key"),
    ("client", "key"),
    ("auth", "key"),
    ("key", "base"),
];
const SENSITIVE_SUFFIXES: [&str; 6] = [
    "token",
    "credential",
    "apikey",
    "secretkey",
    "privkey",
    "accesskey",
];
/// 连接串查询参数里这些名字是签名或密钥（`?sig=`、`?key=`）；作配置键名时 `key` 更常是排序键，不在键名兜底里。
const SENSITIVE_QUERY_NAMES: [&str; 3] = ["key", "sig", "signature"];

/// 一个叶子值：`key` 是展示用的完整路径（数组下标写成 `[0]`），`field` 是去掉下标的字段路径，用来匹配 secret。
pub(super) struct Leaf {
    pub key: String,
    pub field: String,
    pub value: Value,
}

/// 把 section 的值摊平成叶子；空对象与空数组本身算一个叶子，否则配置了空集合的键会消失。
pub(super) fn flatten(namespace: &str, value: &Value) -> Vec<Leaf> {
    let mut leaves = Vec::new();
    walk(namespace.to_owned(), String::new(), value, &mut leaves);
    leaves
}

fn walk(key: String, field: String, value: &Value, leaves: &mut Vec<Leaf>) {
    match value {
        Value::Object(map) if !map.is_empty() => {
            for (name, child) in map {
                let child_field = if field.is_empty() {
                    name.clone()
                } else {
                    format!("{field}.{name}")
                };
                walk(format!("{key}.{name}"), child_field, child, leaves);
            }
        }
        Value::Array(items) if !items.is_empty() => {
            for (index, child) in items.iter().enumerate() {
                walk(format!("{key}[{index}]"), field.clone(), child, leaves);
            }
        }
        _ => leaves.push(Leaf {
            key,
            field,
            value: value.clone(),
        }),
    }
}

/// `path` 等于 `prefix` 或在它下面，按 `.` 分段比较。
pub(super) fn is_under(path: &str, prefix: &str) -> bool {
    path == prefix
        || path
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('.'))
}

/// secret 字段整个子树都隐藏，例如 `headers` 是 secret 时 `headers.authorization` 也隐藏；登记的键里 `*` 匹配任意一段。
pub(super) fn is_secret(field: &str, secret_keys: &[&str]) -> bool {
    secret_keys
        .iter()
        .any(|secret| kxed_core::SectionCheck::matches_key(secret, field))
}

/// 没登记的键按名字兜底：路径里有一段、或相邻两段连起来（`protection.key` 看作 `protection_key`）像凭据，且值是字符串。
/// 数字与布尔不是凭据，`auth.password.max_iterations`、`cors.allow_credentials` 这类开关与上限照常显示。
pub(super) fn looks_secret(leaf: &Leaf) -> bool {
    let segments: Vec<&str> = leaf.field.split('.').collect();
    leaf.value.is_string()
        && (segments.iter().copied().any(is_sensitive_name)
            || segments
                .windows(2)
                .any(|pair| is_sensitive_name(&pair.join("_"))))
}

/// 按 `_`、`-` 分词后看结尾：`refresh_token`、`api_key`、`api_keys` 是，`token_ttl`、`cache_key` 不是。
/// 单独一个 `key` 或 `keys` 不算，它更常是排序键、分区键；带编码后缀的 `key_base64` 只能是密钥材料，算。
pub(super) fn is_sensitive_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let mut words: Vec<&str> = lower.split(['_', '-']).collect();
    let mut encoded = false;
    while words.len() > 1
        && words
            .last()
            .is_some_and(|last| ENCODING_WORDS.contains(last))
    {
        words.pop();
        encoded = true;
    }
    let Some(last) = words.last().copied() else {
        return false;
    };
    let previous = words.len().checked_sub(2).map(|index| words[index]);
    // 复数同样判定：`api_keys`、`tokens` 是一组凭据。原词与去掉结尾 `s` 的词任一命中即可，本身以 s 结尾的词不会被剥坏。
    let singular = last.strip_suffix('s').unwrap_or(last);
    let sensitive = |last: &str| {
        SENSITIVE_WORDS.contains(&last)
            || SENSITIVE_SUFFIXES.contains(&last)
            || (encoded && last == "key")
            || previous.is_some_and(|previous| SENSITIVE_PAIRS.contains(&(previous, last)))
    };
    sensitive(last) || sensitive(singular)
}

pub(super) fn cell(leaf: &Leaf, secret_keys: &[&str]) -> Cell {
    if is_secret(&leaf.field, secret_keys) || looks_secret(leaf) {
        return Cell::from(REDACTED);
    }
    match &leaf.value {
        Value::Null => Cell::Null,
        Value::String(text) => Cell::from(strip_credentials(text)),
        other => Cell::from(other.to_string()),
    }
}

/// 普通字符串里也可能带凭据：连接串 userinfo 的密码、不带 scheme 的 `user:pass@host`，以及 `password=..` 这类键值对。
/// 不交给 URL 解析器：多主机连接串与未编码的密码解析会失败，失败时原样输出就漏了密码；判定从宽，宁可多遮。
pub(super) fn strip_credentials(value: &str) -> String {
    let mut stripped = String::with_capacity(value.len());
    let mut word = String::new();
    for character in value.chars() {
        if character.is_whitespace() {
            stripped.push_str(&strip_word(&word));
            stripped.push(character);
            word.clear();
        } else {
            word.push(character);
        }
    }
    stripped.push_str(&strip_word(&word));
    stripped
}

fn strip_word(word: &str) -> String {
    let mut pieces = word.split("://");
    let first = pieces.next().unwrap_or_default();
    let rest: Vec<&str> = pieces.collect();
    // 没有 scheme 时整个词按 authority 看；有 scheme 时第一片只是 scheme 名。
    let mut stripped = if rest.is_empty() {
        strip_userinfo(first, false)
    } else {
        first.to_owned()
    };
    for piece in rest {
        stripped.push_str("://");
        stripped.push_str(&strip_userinfo(piece, true));
    }
    strip_pairs(&stripped)
}

/// userinfo 到这一片里最后一个 `@` 为止：密码里未编码的 `/ ? # ,` 不会把它截断。
/// scheme 之后没有 `:` 的 userinfo（`https://TOKEN@host`）分不出是用户名还是 token，整段遮掉；
/// 没有 scheme 的 `ops@example.com` 是邮箱，不动。
fn strip_userinfo(piece: &str, after_scheme: bool) -> String {
    let Some(at) = piece.rfind('@') else {
        return piece.to_owned();
    };
    let userinfo = &piece[..at];
    if let Some(colon) = userinfo.find(':') {
        return format!("{}{REDACTED}{}", &piece[..=colon], &piece[at..]);
    }
    let authority = !userinfo.is_empty() && !userinfo.contains(['/', '?', '#']);
    if after_scheme && authority {
        return format!("{REDACTED}{}", &piece[at..]);
    }
    piece.to_owned()
}

/// `?password=p&user=u` 与 `password=p;host=h` 里键名敏感的值，以及 `?sig=`、`?key=` 这类签名与密钥参数。
fn strip_pairs(word: &str) -> String {
    const SEPARATORS: [char; 4] = ['&', ';', '?', '#'];
    let mut stripped = String::with_capacity(word.len());
    let mut rest = word;
    while let Some(equals) = rest.find('=') {
        let name_start = rest[..equals]
            .rfind(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')))
            .map_or(0, |at| at + 1);
        let value = &rest[equals + 1..];
        let value_end = value.find(SEPARATORS).unwrap_or(value.len());
        stripped.push_str(&rest[..=equals]);
        let name = rest[name_start..equals]
            .rsplit('.')
            .next()
            .unwrap_or_default();
        let credential = is_sensitive_name(name)
            || SENSITIVE_QUERY_NAMES.contains(&name.to_ascii_lowercase().as_str());
        if credential && value_end > 0 {
            stripped.push_str(REDACTED);
        } else {
            stripped.push_str(&value[..value_end]);
        }
        rest = &value[value_end..];
    }
    stripped.push_str(rest);
    stripped
}

/// 叶子去掉数组下标的完整键路径。
pub(super) fn key_path(namespace: &str, leaf: &Leaf) -> String {
    if leaf.field.is_empty() {
        namespace.to_owned()
    } else {
        format!("{namespace}.{}", leaf.field)
    }
}

/// 配置里按 secret 判定的字符串值：错误原文可能原样带出它们（例如回显的 token），`config show` 遮掉的值这里同样遮掉。
pub(super) fn secret_values(repository: &ConfigRepository) -> Vec<String> {
    let sources = repository.sources();
    // `get` 会把读过的路径记成已认领，未认领清单要在读取之前取；未认领的 namespace 没有登记的 secret 键，只按名字与连接串判定。
    let unclaimed = repository.unclaimed_namespaces();
    let registered = kxed_core::section_checks()
        .into_iter()
        .filter(|check| repository.contains(check.namespace).unwrap_or(false))
        .map(|check| (check.namespace.to_owned(), check.secret_keys));
    let namespaces = registered.chain(unclaimed.into_iter().map(|namespace| (namespace, &[][..])));
    let mut values = Vec::new();
    for (namespace, secret_keys) in namespaces.collect::<Vec<_>>() {
        let Ok(value) = repository.get::<Value>(&namespace) else {
            continue;
        };
        for leaf in flatten(&namespace, &value) {
            let secret = sources.is_credential(&key_path(&namespace, &leaf))
                || is_secret(&leaf.field, secret_keys)
                || looks_secret(&leaf);
            let Value::String(text) = leaf.value else {
                continue;
            };
            if secret && !text.is_empty() {
                values.push(text);
            } else {
                values.extend(url_password(&text).map(str::to_owned));
            }
        }
    }
    values
}

/// 连接串 userinfo 里的密码：驱动报错时可能只回显密码本身，不带整条连接串。短于这个长度的多是 `postgres:postgres`
/// 这类本地缺省口令，按整词替换会把 scheme 与库名一起遮掉；它们在连接串里仍由 `strip_credentials` 遮掉。
const MIN_BARE_PASSWORD: usize = 12;

fn url_password(text: &str) -> Option<&str> {
    let (_, rest) = text.split_once("://")?;
    let userinfo = &rest[..rest.rfind('@')?];
    if userinfo.contains(['/', '?', '#']) {
        return None;
    }
    let (_, password) = userinfo.split_once(':')?;
    (password.len() >= MIN_BARE_PASSWORD).then_some(password)
}

/// 给运维看的原文：先去掉连接串与键值对里的凭据，再遮掉配置里的 secret 值。
pub(super) fn scrub(text: &str, secrets: &[String]) -> String {
    let mut scrubbed = strip_credentials(text);
    for secret in secrets {
        scrubbed = scrubbed.replace(secret.as_str(), REDACTED);
    }
    scrubbed
}

/// `--all` 时把配置值叠在缺省值上，与 typed section 的合并顺序相同：配置覆盖缺省，对象逐键合并。
pub(super) fn overlay(defaults: Value, configured: Value) -> Value {
    match (defaults, configured) {
        (Value::Object(mut base), Value::Object(top)) => {
            for (key, value) in top {
                let merged = match base.remove(&key) {
                    Some(existing) => overlay(existing, value),
                    None => value,
                };
                base.insert(key, merged);
            }
            Value::Object(base)
        }
        (_, configured) => configured,
    }
}
