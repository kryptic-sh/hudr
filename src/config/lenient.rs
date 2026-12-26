//! Loading a config as far as it can be used: a key that the strict load
//! refuses is dropped and named, and the rest is kept.

use std::fmt::Write as _;
use std::path::Path;

use serde::de::DeserializeOwned;
use toml::Spanned;
use toml::de::{
    DeArray,
    DeTable,
    DeValue,
    ValueDeserializer,
};

use super::{
    Config,
    ConfigError,
    ConfigFiles,
    InvalidValue,
    LayoutConfig,
    OutOfOrder,
    parse_layout,
    read_bounded_file,
};
use crate::format::{
    cut_text,
    sanitize_text,
};

/// Values checked on their own before a file is given up as a whole. It is
/// far more than a config with every key wrong needs, and bounds the time a
/// render spends on a file full of junk.
const MAX_CHECKS: usize = 1024;

/// Dropped keys named in a message; the rest are counted.
const MAX_REPORTED_KEYS: usize = 20;

/// Characters of a dropped key's path shown in a message.
const MAX_KEY_CHARS: usize = 80;

/// Characters shown of the reason a key was dropped.
const MAX_REASON_CHARS: usize = 120;

/// Characters shown of the error for a file that was given up as a whole.
const MAX_ERROR_CHARS: usize = 500;

impl Config {
    /// [`Config::load_from`] that never fails: a key that cannot be used is
    /// dropped, so that it has its default, and every other one is kept. Also
    /// returns each problem as a one-line message of bounded length for a log:
    /// one for each file that has any, none for a valid config.
    ///
    /// In a list the bad entries are dropped, and the list itself only once
    /// nothing is left in it. Of two percentages that do not fit together, the
    /// lower limit is dropped if that settles it, else the upper one, else both.
    /// Nothing is kept of a file that cannot be read, is not TOML or has too many
    /// faults to check in the time a render has. `config.toml` and a sibling
    /// `layout.toml` are loaded apart, and a `layout.toml` of which nothing is
    /// kept leaves the `[layout]` table of `config.toml` in place.
    ///
    /// A file without a fault loads as [`Config::load_from`] does. Use that
    /// one where a person should see the error.
    pub fn load_best_effort(path: Option<&Path>) -> (Self, Vec<String>) {
        let mut problems = Vec::new();
        let Some(path) = path else {
            return (Self::default(), problems);
        };
        let ConfigFiles { config, layout } = ConfigFiles::of(path);
        let mut cfg: Self = load_file(config, &mut problems).unwrap_or_default();
        if let Some(layout) = layout.as_deref()
            && let Some(layout) = load_file(layout, &mut problems)
        {
            cfg.layout = layout;
        }
        (cfg, problems)
    }
}

/// What a config file holds at its root.
trait ConfigFile: DeserializeOwned {
    /// What a render uses when nothing is kept of the file.
    const FALLBACK: &'static str;

    /// The strict load.
    fn parse_file(input: &str, path: &Path) -> Result<Self, ConfigError>;

    /// The checks beyond the type that need no second value.
    fn check_values(&self) -> Result<(), InvalidValue> {
        Ok(())
    }

    /// The checks of one value against another.
    fn check_orders(&self) -> Result<(), OutOfOrder> {
        Ok(())
    }
}

impl ConfigFile for Config {
    const FALLBACK: &'static str = "the default config";

    fn parse_file(input: &str, path: &Path) -> Result<Self, ConfigError> {
        Self::parse_str(input, Some(path))
    }

    fn check_values(&self) -> Result<(), InvalidValue> {
        self.check_context_percents()?;
        self.check_quota_percents()?;
        self.check_colors()
    }

    fn check_orders(&self) -> Result<(), OutOfOrder> {
        self.check_context_order()?;
        self.check_quota_order()
    }
}

impl ConfigFile for LayoutConfig {
    const FALLBACK: &'static str = "the layout set without it";

    fn parse_file(input: &str, path: &Path) -> Result<Self, ConfigError> {
        parse_layout(input, path)
    }
}

/// Load the file at `path`, adding what is wrong with it to `problems`. `None`
/// when it does not exist or nothing is kept of it.
fn load_file<T: ConfigFile>(path: &Path, problems: &mut Vec<String>) -> Option<T> {
    let mut give_up = |err: String| {
        let err = cut_text(err.trim_end(), MAX_ERROR_CHARS);
        problems.push(one_line(&format!("{err}; rendered with {}", T::FALLBACK)));
        None
    };
    let content = match read_bounded_file(path) {
        Ok(content) => content?,
        Err(err) => return give_up(err.to_string()),
    };
    let strict_err = match T::parse_file(&content, path) {
        Ok(cfg) => return Some(cfg),
        Err(err) => err.to_string(),
    };
    let Ok(root) = DeTable::parse(&content) else {
        return give_up(strict_err);
    };
    let Ok((root, dropped)) = keep_usable::<T>(root.into_inner()) else {
        return give_up(format!("too many faults in {}", path.display()));
    };
    let Some((cfg, dropped)) = settle_orders::<T>(root, dropped) else {
        return give_up(strict_err);
    };
    problems.push(dropped_keys_message(path, &dropped));
    cfg
}

/// A one-line message naming the `dropped` keys of the file at `path`.
fn dropped_keys_message(path: &Path, dropped: &[String]) -> String {
    let shown = &dropped[..dropped.len().min(MAX_REPORTED_KEYS)];
    let mut message = format!(
        "ignored config keys in {}: {}",
        path.display(),
        shown.join("; ")
    );
    let hidden = dropped.len() - shown.len();
    if hidden > 0 {
        let _ = write!(message, "; and {hidden} more");
    }
    one_line(&message)
}

fn one_line(text: &str) -> String {
    sanitize_text(text).into_owned()
}

/// The values of `root` that `T` can use, each on its own, and every dropped key
/// with the reason.
fn keep_usable<T: ConfigFile>(
    root: DeTable<'_>,
) -> Result<(DeTable<'_>, Vec<String>), OutOfChecks> {
    let mut sieve = Sieve {
        check: check_alone::<T>,
        checks_left: MAX_CHECKS,
        dropped: Vec::new(),
    };
    let root = sieve.keep_table(root, "", &|value| value)?;
    Ok((root, sieve.dropped))
}

/// Load `root` without the values that do not fit together, adding them to
/// `dropped`. The first of the pair is `None` when nothing is left. `None`
/// overall when the fault of the file is not in a key.
fn settle_orders<T: ConfigFile>(
    mut root: DeTable<'_>,
    mut dropped: Vec<String>,
) -> Option<(Option<T>, Vec<String>)> {
    let cfg = loop {
        if root.is_empty() {
            break None;
        }
        let cfg: T = load_table(&root)?;
        let Err(order) = cfg.check_orders() else {
            break Some(cfg);
        };
        dropped.extend(settle_order::<T>(&mut root, &order)?);
    };
    (!dropped.is_empty()).then_some((cfg, dropped))
}

/// Settle `order` by dropping the lower limit if that is enough, else the upper
/// one, else both: without one key its default holds, which the other may not
/// fit either. Returns each dropped key with the reason.
fn settle_order<T: ConfigFile>(root: &mut DeTable<'_>, order: &OutOfOrder) -> Option<Vec<String>> {
    let table = table_mut(root, order.table)?;
    let mut set = vec![order.key, order.max_key];
    set.retain(|key| table.contains_key(*key));
    let is_pair = set.len() == 2;
    for key in &set {
        let mut without = root.clone();
        table_mut(&mut without, order.table)?.remove(*key);
        let cfg: T = load_table(&without)?;
        // Another pair may still be out of order, which is not its fault.
        if !matches!(cfg.check_orders(), Err(left) if left.table == order.table) {
            *root = without;
            return Some(vec![describe_order(order, key, is_pair)]);
        }
    }
    let table = table_mut(root, order.table)?;
    for key in &set {
        table.remove(*key);
    }
    // With neither set there is nothing to drop, and no way to go on.
    is_pair.then(|| {
        set.iter()
            .map(|key| describe_order(order, key, is_pair))
            .collect()
    })
}

/// `key`, one of the two in `order`, with the reason it was dropped. Where the
/// file does not set both (`is_pair`), the other's value is a default, which is
/// not given as if the file had it.
fn describe_order(order: &OutOfOrder, key: &str, is_pair: bool) -> String {
    let OutOfOrder {
        table,
        key: lower,
        val,
        max_key: upper,
        max_val,
    } = order;
    let text = match (key == *lower, is_pair) {
        // Its text starts with the lower key.
        (true, true) => order.to_string(),
        (false, true) => format!("{table}.{upper}: {order}"),
        (true, false) => format!("{table}.{lower} ({val}) is above the default {upper}"),
        (false, false) => format!("{table}.{upper} ({max_val}) is below the default {lower}"),
    };
    cut_text(&text, MAX_KEY_CHARS + MAX_REASON_CHARS).into_owned()
}

/// The table at the dotted path `table`.
fn table_mut<'a, 'i>(root: &'a mut DeTable<'i>, table: &str) -> Option<&'a mut DeTable<'i>> {
    table
        .split('.')
        .try_fold(root, |at, name| match at.get_mut(name)?.get_mut() {
            DeValue::Table(table) => Some(table),
            _ => None,
        })
}

fn load_table<T: ConfigFile>(root: &DeTable<'_>) -> Option<T> {
    T::deserialize(as_file(DeValue::Table(root.clone()))).ok()
}

/// `root` as the strict load reads a file, so that both accept the same.
fn as_file(root: DeValue<'_>) -> ValueDeserializer<'_> {
    ValueDeserializer::from(unplaced(root))
}

/// `value` without its place in the file, which no message here gives.
fn unplaced(value: DeValue<'_>) -> Spanned<DeValue<'_>> {
    Spanned::new(0..0, value)
}

/// Why a value cannot be used.
enum Fault {
    Type(toml::de::Error),
    Value(InvalidValue),
}

impl Fault {
    /// The key at `path` with the reason.
    fn describe(&self, path: &str) -> String {
        match self {
            Self::Type(err) => format!(
                "{}: {}",
                cut_text(path, MAX_KEY_CHARS),
                cut_text(err.message(), MAX_REASON_CHARS)
            ),
            // Its text starts with the key, one of ours.
            Self::Value(err) => {
                cut_text(&err.to_string(), MAX_KEY_CHARS + MAX_REASON_CHARS).into_owned()
            }
        }
    }
}

/// Whether `T` can use `root`, a file with a single value in it.
fn check_alone<T: ConfigFile>(root: DeValue<'_>) -> Result<(), Fault> {
    T::deserialize(as_file(root))
        .map_err(Fault::Type)?
        .check_values()
        .map_err(Fault::Value)
}

/// Every check a [`Sieve`] may make is used up.
struct OutOfChecks;

/// Sorts the usable values of a file from the others.
struct Sieve {
    check: fn(DeValue<'_>) -> Result<(), Fault>,
    checks_left: usize,
    /// Each dropped key with the reason.
    dropped: Vec<String>,
}

impl Sieve {
    fn check(&mut self, root: DeValue<'_>) -> Result<Result<(), Fault>, OutOfChecks> {
        self.checks_left = self.checks_left.checked_sub(1).ok_or(OutOfChecks)?;
        Ok((self.check)(root))
    }

    /// What can be used of `value`, the one at `path`. `alone` builds the root
    /// of a file that holds only a value at that place: whether a value can be
    /// used does not depend on its siblings.
    ///
    /// A table or a list is searched only where one belongs, so the search
    /// stops at the schema's depth however deep the file nests.
    fn keep<'i>(
        &mut self,
        value: DeValue<'i>,
        path: &str,
        alone: &dyn Fn(DeValue<'i>) -> DeValue<'i>,
    ) -> Result<Option<DeValue<'i>>, OutOfChecks> {
        let Err(fault) = self.check(alone(value.clone()))? else {
            return Ok(Some(value));
        };
        let is_container = value.is_table() || value.is_array();
        let table_belongs =
            is_container && self.check(alone(DeValue::Table(DeTable::new())))?.is_ok();
        match value {
            DeValue::Table(table) if table_belongs => {
                return Ok(Some(DeValue::Table(self.keep_table(table, path, alone)?)));
            }
            // An empty list also reads where a table belongs: ruled out first.
            DeValue::Array(list)
                if !table_belongs && self.check(alone(DeValue::Array(DeArray::new())))?.is_ok() =>
            {
                let mark = self.dropped.len();
                let list = DeValue::Array(self.keep_list(list, path, alone)?);
                // An empty list is a setting of its own (a side without
                // segments), and not what this one asked for.
                if !is_blank(&list) {
                    return Ok(Some(list));
                }
                self.dropped.truncate(mark);
            }
            _ => {}
        }
        self.dropped.push(fault.describe(path));
        Ok(None)
    }

    fn keep_table<'i>(
        &mut self,
        table: DeTable<'i>,
        path: &str,
        alone: &dyn Fn(DeValue<'i>) -> DeValue<'i>,
    ) -> Result<DeTable<'i>, OutOfChecks> {
        let mut kept = DeTable::new();
        for (key, value) in table {
            let key_path = if path.is_empty() {
                key.get_ref().to_string()
            } else {
                format!("{path}.{}", key.get_ref())
            };
            let alone = |value| {
                alone(DeValue::Table(DeTable::from_iter([(
                    key.clone(),
                    unplaced(value),
                )])))
            };
            if let Some(value) = self.keep(value.into_inner(), &key_path, &alone)? {
                kept.insert(key, unplaced(value));
            }
        }
        Ok(kept)
    }

    fn keep_list<'i>(
        &mut self,
        list: DeArray<'i>,
        path: &str,
        alone: &dyn Fn(DeValue<'i>) -> DeValue<'i>,
    ) -> Result<DeArray<'i>, OutOfChecks> {
        let mut kept = DeArray::new();
        for (i, value) in list.into_iter().enumerate() {
            let alone = |value| alone(DeValue::Array(DeArray::from_iter([unplaced(value)])));
            let item_path = format!("{path}[{i}]");
            if let Some(value) = self.keep(value.into_inner(), &item_path, &alone)? {
                kept.push(unplaced(value));
            }
        }
        Ok(kept)
    }
}

/// Whether there is nothing in `value` but empty lists and tables.
fn is_blank(value: &DeValue<'_>) -> bool {
    match value {
        DeValue::Array(list) => list.iter().all(|value| is_blank(value.get_ref())),
        DeValue::Table(table) => table.iter().all(|(_, value)| is_blank(value.get_ref())),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use toml::{
        Table,
        Value,
    };

    use super::*;
    use crate::config::overrides::tests::non_default_config;
    use crate::config::{
        CONFIG_MAX_BYTES,
        DirStyle,
        LayoutLine,
        LayoutPreset,
        SegmentId,
    };
    use crate::theme::{
        IconMode,
        ThemePreset,
    };

    /// The config a render uses for `config.toml` with `input`, and the
    /// problems, with the path of the directory left out of them.
    fn load(input: &str) -> (Config, Vec<String>) {
        load_files(Some(input), None)
    }

    fn load_files(config: Option<&str>, layout: Option<&str>) -> (Config, Vec<String>) {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("config.toml");
        for (name, content) in [("config.toml", config), ("layout.toml", layout)] {
            if let Some(content) = content {
                std::fs::write(tmp.path().join(name), content).unwrap();
            }
        }
        let (cfg, problems) = Config::load_best_effort(Some(&path));
        let dir = tmp.path().join("");
        let dir = dir.to_str().unwrap();
        (cfg, problems.iter().map(|p| p.replace(dir, "")).collect())
    }

    /// `input` loads as `rest` does, and its one problem is that it dropped
    /// `keys`, in this order, each entry starting as given.
    #[track_caller]
    fn assert_drops(input: &str, keys: &[&str], rest: &str) {
        assert!(Config::parse_str(input, None).is_err(), "{input}");
        let (cfg, problems) = load(input);
        assert_eq!(cfg, Config::parse_str(rest, None).unwrap(), "{input}");
        let [problem] = problems.as_slice() else {
            panic!("{problems:?}");
        };
        let named = problem
            .strip_prefix("ignored config keys in config.toml: ")
            .unwrap_or_else(|| panic!("{problem}"));
        let named: Vec<&str> = named.split("; ").collect();
        assert_eq!(named.len(), keys.len(), "{problem}");
        for (entry, key) in named.iter().zip(keys) {
            assert!(entry.starts_with(key), "{entry:?} is not about {key}");
        }
    }

    #[test]
    fn a_config_without_a_fault_loads_as_the_strict_load_does() {
        let input =
            "theme = \"nord\"\n[segments.context]\nwarn_percent = 90\ncritical_percent = 95\n";
        assert_eq!(
            load(input),
            (Config::parse_str(input, None).unwrap(), Vec::new())
        );
        assert_eq!(load_files(None, None), (Config::default(), Vec::new()));
        assert_eq!(
            Config::load_best_effort(None),
            (Config::default(), Vec::new())
        );
    }

    #[test]
    fn an_unknown_key_drops_alone() {
        assert_drops(
            "bogus = 1\ntheme = \"nord\"\n",
            &["bogus: unknown field `bogus`, expected one of "],
            "theme = \"nord\"\n",
        );
        // Also inside a table, whose other keys stay, and a whole table.
        assert_drops(
            "[segments.dir]\nbogus = 1\nstyle = \"tilde\"\n[segments.nope]\nx = 1\n[segments.cost]\nenabled = true\n",
            &["segments.dir.bogus: ", "segments.nope: unknown field"],
            "[segments.dir]\nstyle = \"tilde\"\n[segments.cost]\nenabled = true\n",
        );
    }

    #[test]
    fn a_value_of_the_wrong_type_drops_alone() {
        assert_drops(
            "separator = 5\ntheme = \"nord\"\n[segments.dir]\nbold = \"yes\"\npriority = 9\n",
            &[
                "segments.dir.bold: invalid type: string \"yes\", expected a boolean",
                "separator: invalid type: integer `5`, expected a string",
            ],
            "theme = \"nord\"\n[segments.dir]\npriority = 9\n",
        );
    }

    #[test]
    fn a_value_out_of_range_drops_alone() {
        assert_drops(
            "[layout]\npadding_cols = -1\nfallback_width_cols = 70\n[segments.dir]\npriority = 256\nmax_width_cols = 99999999999999999999\nbold = true\n",
            &[
                "layout.padding_cols: ",
                "segments.dir.max_width_cols: ",
                "segments.dir.priority: ",
            ],
            "[layout]\nfallback_width_cols = 70\n[segments.dir]\nbold = true\n",
        );
        assert_drops(
            "[segments.context]\nwarn_percent = 150\ncritical_percent = 80\n[segments.quota]\nshow_below_percent = -1\ngauge = \"used\"\n",
            &[
                "segments.context.warn_percent (150) must be between 0.0 and 100.0",
                "segments.quota.show_below_percent (-1) must be between 0.0 and 100.0",
            ],
            "[segments.context]\ncritical_percent = 80\n[segments.quota]\ngauge = \"used\"\n",
        );
    }

    #[test]
    fn of_two_percentages_the_wrong_way_round_the_one_that_settles_it_goes() {
        assert_drops(
            "[segments.context]\nwarn_percent = 95\ncritical_percent = 90\nbold_filled = true\n",
            &["segments.context.warn_percent (95) cannot exceed critical_percent (90)"],
            "[segments.context]\ncritical_percent = 90\nbold_filled = true\n",
        );
        // Without the lower limit its default would be above the upper one too.
        assert_drops(
            "[segments.context]\nwarn_percent = 60\ncritical_percent = 40\n[segments.quota]\ncritical_remaining_percent = 5\nwarn_remaining_percent = 3\n",
            &[
                "segments.context.critical_percent: segments.context.warn_percent (60) cannot exceed critical_percent (40)",
                "segments.quota.warn_remaining_percent: segments.quota.critical_remaining_percent (5) cannot exceed warn_remaining_percent (3)",
            ],
            "[segments.context]\nwarn_percent = 60\n[segments.quota]\ncritical_remaining_percent = 5\n",
        );
        // Neither fits the default of the other.
        assert_drops(
            "[segments.context]\nwarn_percent = 95\ncritical_percent = 40\nbold_filled = true\n",
            &[
                "segments.context.warn_percent (95) cannot exceed critical_percent (40)",
                "segments.context.critical_percent: segments.context.warn_percent (95) cannot",
            ],
            "[segments.context]\nbold_filled = true\n",
        );
        // Against a default, the one that is set goes, and the message does not
        // give the default as if the file had it.
        assert_drops(
            "[segments.context]\ncritical_percent = 50\n[segments.quota]\nwarn_remaining_percent = 1\ngauge = \"used\"\n",
            &[
                "segments.context.critical_percent (50) is below the default warn_percent",
                "segments.quota.warn_remaining_percent (1) is below the default critical_remaining_percent",
            ],
            "[segments.quota]\ngauge = \"used\"\n",
        );
        assert_drops(
            "[segments.context]\nwarn_percent = 90\nbold_filled = true\n",
            &["segments.context.warn_percent (90) is above the default critical_percent"],
            "[segments.context]\nbold_filled = true\n",
        );
        // A pair that fits together but not with the defaults stays, whatever
        // else is wrong in its table.
        assert_drops(
            "[segments.context]\nwarn_percent = 90\ncritical_percent = 95\nbogus = 1\n",
            &["segments.context.bogus: "],
            "[segments.context]\nwarn_percent = 90\ncritical_percent = 95\n",
        );
    }

    #[test]
    fn an_unknown_enum_spelling_drops_alone() {
        assert_drops(
            "theme = \"norde\"\nicons = \"ascii\"\n[layout]\npreset = \"three-line\"\nmode = \"wrap\"\n",
            &[
                "layout.preset: unknown variant",
                "theme: unknown variant `norde`",
            ],
            "icons = \"ascii\"\n[layout]\nmode = \"wrap\"\n",
        );
    }

    #[test]
    fn a_color_that_does_not_resolve_drops_alone() {
        assert_drops(
            "theme = \"nord\"\n[palette]\ndir_fg = \"teal\"\ngit_fg = \"#010203\"\n[segments.dir]\nfg = \"#abc\"\nbg = 300\nbold = true\n",
            &[
                "palette.dir_fg: unrecognized color 'teal'",
                "segments.dir.bg: ANSI-256 color index 300",
                "segments.dir.fg: invalid hex color '#abc'",
            ],
            "theme = \"nord\"\n[palette]\ngit_fg = \"#010203\"\n[segments.dir]\nbold = true\n",
        );
    }

    #[test]
    fn a_table_in_place_of_a_value_and_the_reverse_drop_whole() {
        assert_drops(
            "palette = 5\nlayout = [\"dir\"]\nicons = \"ascii\"\n[theme]\nname = \"nord\"\n[segments]\ndir = \"tilde\"\n[segments.git]\nbold = true\n[segments.git.icon]\nx = 1\n",
            &[
                "layout: ",
                "palette: ",
                "segments.dir: ",
                "segments.git.icon: ",
                "theme: ",
            ],
            "icons = \"ascii\"\n[segments.git]\nbold = true\n",
        );
        // Even where an entry of the list would do: serde reads a list in place
        // of a table by position.
        assert_drops(
            "palette = [\"#010203\", 5.5]\nicons = \"ascii\"\n",
            &["palette: "],
            "icons = \"ascii\"\n",
        );
    }

    #[test]
    fn an_unknown_name_in_a_list_costs_only_that_entry() {
        assert_drops(
            "[layout]\nleft = [\"dir\", \"gti\", \"model\", 5]\nright = [\"cost\"]\n",
            &["layout.left[1]: unknown variant `gti`", "layout.left[3]: "],
            "[layout]\nleft = [\"dir\", \"model\"]\nright = [\"cost\"]\n",
        );
        // A list with nothing left in it is dropped, not emptied: an empty
        // side would be a setting of its own.
        assert_drops(
            "[layout]\nleft = [\"gti\", \"modle\"]\nright = []\n",
            &["layout.left: unknown variant `gti`"],
            "[layout]\nright = []\n",
        );
    }

    #[test]
    fn a_bad_row_leaves_the_other_rows() {
        assert_drops(
            "[layout]\npadding_cols = 2\n[[layout.lines]]\nleft = [\"dir\"]\nmiddle = [\"git\"]\n[[layout.lines]]\nleft = [\"gti\", \"model\"]\nright = 5\n",
            &[
                "layout.lines[0].middle: ",
                "layout.lines[1].left[0]: ",
                "layout.lines[1].right: ",
            ],
            "[layout]\npadding_cols = 2\n[[layout.lines]]\nleft = [\"dir\"]\n[[layout.lines]]\nleft = [\"model\"]\n",
        );
        assert_drops(
            "[layout]\nlines = [5, { left = [\"dir\"] }]\n",
            &["layout.lines[0]: "],
            "[[layout.lines]]\nleft = [\"dir\"]\n",
        );
        // Rows with no segment left would be a blank bar.
        assert_drops(
            "[layout]\nleft = [\"git\"]\n[[layout.lines]]\nlfet = [\"dir\"]\nright = []\n",
            &["layout.lines: unknown field `lfet`"],
            "[layout]\nleft = [\"git\"]\n",
        );
    }

    #[test]
    fn a_dropped_key_has_the_default_of_the_preset() {
        let (cfg, _) = load("[layout]\npreset = \"two-line\"\nleft = 5\n");
        assert_eq!(cfg.layout, LayoutConfig::from_preset(LayoutPreset::TwoLine));
    }

    #[test]
    fn a_fault_in_one_file_does_not_cost_the_other() {
        let good_config = "theme = \"nord\"\n[layout]\nleft = [\"git\"]\n";
        let good_layout = "[[lines]]\nleft = [\"model\"]\n";
        let model_row = vec![LayoutLine {
            left: vec![SegmentId::Model],
            right: Vec::new(),
        }];

        // A bad key in each: both files keep their other keys.
        let (cfg, problems) = load_files(
            Some("theme = \"nord\"\nbogus = 1\n"),
            Some("padding_cols = -1\n[[lines]]\nleft = [\"model\", \"gti\"]\n"),
        );
        assert_eq!(cfg.theme, ThemePreset::Nord);
        assert_eq!(cfg.layout.lines, model_row);
        assert_eq!(cfg.layout.padding_cols, 0);
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert!(problems[0].starts_with("ignored config keys in config.toml: bogus: "));
        assert!(problems[1].starts_with("ignored config keys in layout.toml: lines[0].left[1]: "));
        assert!(problems[1].contains("; padding_cols: "));

        // A config.toml that is no TOML at all.
        let (cfg, problems) = load_files(Some("theme = [broken\n"), Some(good_layout));
        assert_eq!(cfg.theme, ThemePreset::default());
        assert_eq!(cfg.layout.lines, model_row);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].starts_with("invalid TOML in config.toml: "));
        assert!(problems[0].ends_with("; rendered with the default config"));

        // A layout.toml of which nothing is kept: no TOML, or, a likely
        // mistake, with the table it already stands for.
        for (layout, start) in [
            ("lines = [broken\n", "invalid TOML in layout.toml: "),
            (
                "[layout]\npadding_cols = 3\n",
                "ignored config keys in layout.toml: layout: ",
            ),
        ] {
            let (cfg, problems) = load_files(Some(good_config), Some(layout));
            assert_eq!(cfg, Config::parse_str(good_config, None).unwrap());
            assert_eq!(problems.len(), 1, "{problems:?}");
            assert!(problems[0].starts_with(start), "{problems:?}");
        }
    }

    #[test]
    fn nothing_is_kept_of_a_file_that_cannot_be_read() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("config.toml");
        let load = |content: &[u8]| {
            std::fs::write(&path, content).unwrap();
            let (cfg, problems) = Config::load_best_effort(Some(&path));
            assert_eq!(cfg, Config::default());
            assert_eq!(problems.len(), 1, "{problems:?}");
            assert!(
                problems[0].ends_with("; rendered with the default config"),
                "{problems:?}"
            );
            problems.concat()
        };

        assert!(load(b"theme = \"nord\"\nseparator = \"\xff\"\n").starts_with("failed to read "));
        let mut huge = b"theme = \"nord\"\n".to_vec();
        huge.resize(usize::try_from(CONFIG_MAX_BYTES).unwrap() + 1, b'#');
        assert!(load(&huge).contains("file exceeds maximum size"));

        // A directory in its place.
        let (cfg, problems) = Config::load_best_effort(Some(tmp.path()));
        assert_eq!(cfg, Config::default());
        assert_eq!(problems.len(), 1, "{problems:?}");
    }

    #[test]
    fn a_message_is_one_line_of_bounded_length() {
        let (_, problems) = load("bogus = 1\ntheme = \"norde\"\n");
        assert_eq!(
            problems,
            [
                "ignored config keys in config.toml: bogus: unknown field `bogus`, expected one of \
                 `theme`, `icons`, `color`, `separator`, `layout`, `palette`, `segments`, `codex`; \
                 theme: unknown variant `norde`, expected one of `tokyonight`, `tokyonight-storm`, \
                 `classic`, `catppuccin-mocha`, `nord`"
            ]
        );

        // Many keys, and a long key, value and color with control characters.
        let long = "\\n\\u001b".repeat(2000);
        let mut input = format!(
            "\"{long}\" = 1\ntheme = \"{long}\"\nicons = \"ascii\"\n[palette]\ndir_fg = \"{long}\"\n"
        );
        for i in 0..MAX_REPORTED_KEYS {
            writeln!(input, "bogus{i} = 1").unwrap();
        }
        let (cfg, problems) = load(&input);
        assert_eq!(cfg.icons, IconMode::Ascii);
        let problem = problems.concat();
        assert!(problem.ends_with("; and 3 more"), "{problem}");
        assert!(!problem.contains(char::is_control), "{problem:?}");
        let max = MAX_REPORTED_KEYS * (MAX_KEY_CHARS + MAX_REASON_CHARS + 10) + 100;
        assert!(problem.chars().count() < max, "{problem}");

        // A long color, whose message is not the parser's.
        let (_, problems) = load(&format!("[palette]\ndir_fg = \"{long}\"\n"));
        let max =
            "ignored config keys in config.toml: ".len() + MAX_KEY_CHARS + MAX_REASON_CHARS + 1;
        assert!(problems[0].contains(": palette.dir_fg: unrecognized color '"));
        assert!(problems[0].chars().count() <= max, "{problems:?}");

        // A percentage with hundreds of digits, alone and in a pair.
        for lower in ["", "warn_percent = 60\n"] {
            let (_, problems) = load(&format!(
                "[segments.context]\n{lower}critical_percent = 5e-324\n"
            ));
            assert!(problems[0].contains(": segments.context.critical_percent"));
            assert!(problems[0].chars().count() <= max, "{problems:?}");
        }

        // The error for a file that is given up quotes a line of it.
        let (_, problems) = load(&format!("theme = [\"{}\n", "x".repeat(100_000)));
        assert!(problems[0].chars().count() < MAX_ERROR_CHARS + 100);
        assert!(problems[0].ends_with("; rendered with the default config"));
    }

    #[test]
    fn an_old_max_width_is_logged_with_its_new_name_in_every_segment() {
        let segments = Value::try_from(Config::default().segments).unwrap();
        for name in segments.as_table().unwrap().keys() {
            // It has no width to limit.
            if name == "context" {
                continue;
            }
            let (_, problems) = load(&format!("[segments.{name}]\nmax_width = 12\n"));
            let start = format!(
                "ignored config keys in config.toml: segments.{name}.max_width: unknown field \
                 `max_width`, expected one of "
            );
            assert!(problems[0].starts_with(&start), "{problems:?}");
            assert!(problems[0].contains("`max_width_cols`"), "{problems:?}");
        }
    }

    #[test]
    fn a_config_with_every_key_wrong_is_still_sorted_key_by_key() {
        fn spoil(value: &mut Value) {
            match value {
                Value::Table(table) => table.iter_mut().for_each(|(_, v)| spoil(v)),
                Value::Array(list) if !list.is_empty() => list.iter_mut().for_each(spoil),
                // No key takes a date.
                _ => *value = Value::Datetime("2026-12-27".parse().unwrap()),
            }
        }
        let mut table = Table::try_from(non_default_config()).unwrap();
        table.iter_mut().for_each(|(_, v)| spoil(v));
        // The one key left right shows that the file was not given up.
        table.insert("theme".into(), "nord".into());
        let (cfg, problems) = load(&toml::to_string(&table).unwrap());
        assert_eq!(cfg.theme, ThemePreset::Nord);
        assert_eq!(cfg.segments.dir.style, DirStyle::default());
        assert!(problems[0].contains(" more"), "{problems:?}");
    }

    #[test]
    fn a_file_full_of_junk_is_given_up_after_a_bounded_number_of_checks() {
        let mut input = String::from("theme = \"nord\"\n");
        for i in 0..=MAX_CHECKS {
            writeln!(input, "k{i} = 1").unwrap();
        }
        let (cfg, problems) = load(&input);
        assert_eq!(cfg, Config::default());
        assert_eq!(
            problems,
            ["too many faults in config.toml; rendered with the default config"]
        );
    }
}
