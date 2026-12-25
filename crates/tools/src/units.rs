//! "5 ft 3 in to cm", "100 km/h in mph".
use crate::calc;
use crate::number::{Number, grouped};

/// What is measured, and its units: the names, the first one as shown, and how much one is of the first unit. The amounts are sums.
type Kind = (&'static str, &'static [(&'static str, &'static str)]);

#[rustfmt::skip]
const KINDS: &[Kind] = &[
    ("Length", &[
        ("m|metre|meter", "1"), ("km|kilometre|kilometer", "1000"), ("dm|decimetre|decimeter", "0.1"), ("cm|centimetre|centimeter", "0.01"),
        ("mm|millimetre|millimeter", "0.001"), ("µm|um|μm|micron|micrometre|micrometer", "1e-6"), ("nm|nanometre|nanometer", "1e-9"),
        ("mi|mile", "1609.344"), ("yd|yard", "0.9144"), ("ft|foot|feet|'|′|’", "0.3048"), ("in|inch|inches|\"|″|”", "0.0254"),
        ("nmi|NM|nautical mile", "1852"), ("au|astronomical unit", "149597870700"), ("ly|light year|light-year|lightyear", "9460730472580800"),
        ("pc|parsec", "149597870700*648000/pi"),
    ]),
    ("Mass", &[
        ("g|gram|gramme", "1"), ("kg|kilo|kilogram|kilogramme", "1000"), ("mg|milligram", "0.001"), ("µg|ug|μg|mcg|microgram", "1e-6"),
        ("t|tonne|metric ton|ton", "1e6"), ("lb|lbs|pound", "453.59237"), ("oz|ounce", "28.349523125"), ("st|stone", "6350.29318"),
        ("US ton|short ton", "907184.74"), ("long ton|imperial ton|uk ton", "1016046.9088"), ("ct|carat", "0.2"),
    ]),
    ("Volume", &[
        ("l|litre|liter", "1"), ("ml|millilitre|milliliter|cc", "0.001"), ("cl|centilitre|centiliter", "0.01"), ("dl|decilitre|deciliter", "0.1"),
        ("hl|hectolitre|hectoliter", "100"), ("m³|m3|m^3|cubic metre|cubic meter", "1000"), ("dm³|dm3|cubic decimetre|cubic decimeter", "1"),
        ("cm³|cm3|cm^3|cubic centimetre|cubic centimeter", "0.001"), ("mm³|mm3|mm^3|cubic millimetre|cubic millimeter", "1e-6"),
        ("ft³|ft3|ft^3|cu ft|cubic foot|cubic feet", "28.316846592"), ("in³|in3|in^3|cu in|cubic inch|cubic inches", "0.016387064"),
        ("yd³|yd3|yd^3|cubic yard", "764.554857984"), ("US gal|gal|gallon", "3.785411784"), ("US qt|qt|quart", "0.946352946"),
        ("US pt|pt|pint", "0.473176473"), ("US cup|cup", "0.2365882365"), ("US fl oz|fl oz|floz|fluid ounce", "0.0295735295625"),
        ("US tbsp|tbsp|tablespoon", "0.01478676478125"), ("US tsp|tsp|teaspoon", "0.00492892159375"),
        ("imperial gal|imp gal|uk gal|imperial gallon|uk gallon", "4.54609"), ("imperial pt|imp pt|uk pt|imperial pint|uk pint", "0.56826125"),
        ("imperial fl oz|imp fl oz|uk fl oz|imperial fluid ounce|uk fluid ounce", "0.0284130625"),
    ]),
    ("Area", &[
        ("m²|m2|m^2|sqm|sq m|square metre|square meter", "1"), ("km²|km2|km^2|sq km|square kilometre|square kilometer", "1e6"),
        ("cm²|cm2|cm^2|sq cm|square centimetre|square centimeter", "0.0001"), ("mm²|mm2|mm^2|sq mm|square millimetre|square millimeter", "1e-6"),
        ("ha|hectare", "10000"), ("ac|acre", "4046.8564224"), ("ft²|ft2|ft^2|sqft|sq ft|square foot|square feet", "0.09290304"),
        ("in²|in2|in^2|sq in|square inch|square inches", "0.00064516"), ("yd²|yd2|yd^2|sq yd|square yard", "0.83612736"),
        ("mi²|mi2|mi^2|sq mi|square mile", "2589988.110336"),
    ]),
    ("Speed", &[
        ("m/s|mps|metres per second|meters per second", "1"), ("km/h|kmh|kph|kmph|kilometres per hour|kilometers per hour", "1/3.6"),
        ("mph|mi/h|miles per hour", "0.44704"), ("kn|kt|kts|knot", "1852/3600"), ("ft/s|fps|feet per second", "0.3048"),
        ("km/s|kilometres per second|kilometers per second", "1000"),
    ]),
    ("Time", &[
        ("s|sec|second", "1"), ("ms|millisecond", "0.001"), ("µs|us|μs|microsecond", "1e-6"), ("ns|nanosecond", "1e-9"), ("min|minute", "60"),
        ("h|hr|hour", "3600"), ("d|day", "86400"), ("wk|week", "604800"), ("months|month", "365.2425*86400/12"), ("years|yr|year", "365.2425*86400"),
        ("decades|decade", "3652.425*86400"), ("centuries|century", "36524.25*86400"),
    ]),
    // kB counts in thousands and KiB in 1024. In small letters it's bytes: few mean millibits with mb.
    ("Data", &[
        ("B|byte", "1"), ("kB|KB|kb|kilobyte", "1e3"), ("MB|mb|megabyte", "1e6"), ("GB|gb|gigabyte", "1e9"), ("TB|tb|terabyte", "1e12"),
        ("PB|pb|petabyte", "1e15"), ("KiB|kibibyte", "2^10"), ("MiB|mebibyte", "2^20"), ("GiB|gibibyte", "2^30"), ("TiB|tebibyte", "2^40"),
        ("PiB|pebibyte", "2^50"), ("bit|b", "1/8"), ("kbit|Kb|kilobit", "125"), ("Mbit|Mb|megabit", "125e3"), ("Gbit|Gb|gigabit", "125e6"),
        ("Tbit|Tb|terabit", "125e9"),
    ]),
    ("Data rate", &[
        ("B/s", "1"), ("kB/s|KB/s|kb/s", "1e3"), ("MB/s|mb/s|MBps", "1e6"), ("GB/s|gb/s|GBps", "1e9"), ("KiB/s", "2^10"), ("MiB/s", "2^20"),
        ("GiB/s", "2^30"), ("bit/s|bps", "1/8"), ("kbit/s|kbps", "125"), ("Mbit/s|Mbps|mbps|Mb/s", "125e3"), ("Gbit/s|Gbps|gbps|Gb/s", "125e6"),
    ]),
    ("Energy", &[
        ("J|joule", "1"), ("kJ|kilojoule", "1e3"), ("MJ|megajoule", "1e6"), ("Wh|watt hour", "3600"), ("kWh|kilowatt hour", "3.6e6"),
        ("MWh|megawatt hour", "3.6e9"), ("cal|calorie", "4.184"), ("kcal|kilocalorie", "4184"), ("BTU", "1055.05585262"), ("eV|electronvolt", "1.602176634e-19"),
    ]),
    ("Power", &[
        ("W|watt", "1"), ("kW|kilowatt", "1e3"), ("MW|megawatt", "1e6"), ("GW|gigawatt", "1e9"), ("hp|horsepower", "745.69987158227022"),
        ("PS|metric horsepower", "735.49875"),
    ]),
    ("Pressure", &[
        ("Pa|pascal", "1"), ("hPa|hectopascal", "100"), ("kPa|kilopascal", "1e3"), ("MPa|megapascal", "1e6"), ("bar|bars", "1e5"), ("mbar|millibar", "100"),
        ("psi|pounds per square inch", "0.45359237*9.80665/0.0254^2"), ("atm|atmosphere", "101325"), ("mmHg|mm Hg", "133.322387415"),
        ("Torr", "101325/760"), ("inHg|in Hg", "3386.388640341"),
    ]),
    ("Angle", &[
        ("°|deg|degree", "1"), ("rad|radian", "180/pi"), ("mrad|milliradian", "0.18/pi"), ("gon|grad|gradian", "0.9"), ("arcmin|arcminute", "1/60"),
        ("arcsec|arcsecond", "1/3600"), ("turns|turn|revolution", "360"),
    ]),
    ("Frequency", &[("Hz|hertz", "1"), ("kHz|kilohertz", "1e3"), ("MHz|megahertz", "1e6"), ("GHz|gigahertz", "1e9"), ("rpm", "1/60")]),
    ("Force", &[("N|newton", "1"), ("kN|kilonewton", "1e3"), ("lbf|pound-force", "4.4482216152605"), ("kgf|kilogram-force", "9.80665")]),
    // Kelvin per degree. Where 0 is comes from `ZERO`.
    ("Temperature", &[
        ("K|kelvin", "1"), ("°C|c|℃|celsius|centigrade|degrees c|degrees celsius|deg c", "1"),
        ("°F|f|℉|fahrenheit|degrees f|degrees fahrenheit|deg f", "5/9"),
    ]),
];

/// 0 °C and 0 °F in kelvin.
const ZERO: &[(&str, &str)] = &[("°C", "273.15"), ("°F", "45967/180")];

#[derive(Clone, Copy, PartialEq)]
struct Unit {
    kind: &'static str,
    name: &'static str,
    factor: &'static str,
}

/// Exactly as written first, because Mb and MB differ. Then in any case, and without the s of a plural.
fn unit(text: &str) -> Option<Unit> {
    let find = |same: &dyn Fn(&str) -> bool| {
        KINDS.iter().find_map(|(kind, units)| {
            let (names, factor) = units.iter().find(|(names, _)| names.split('|').any(same))?;
            Some(Unit { kind, name: names.split('|').next()?, factor })
        })
    };
    let lower = text.to_lowercase();
    let single = lower.strip_suffix('s').filter(|s| s.chars().count() > 2);
    find(&|n| n == text).or_else(|| find(&|n| n.to_lowercase() == lower)).or_else(|| {
        find(&|n| single.is_some_and(|s| s == n.to_lowercase() || lower == format!("{}s", n.replacen(' ', "s ", 1).to_lowercase())))
    })
}

impl Unit {
    fn factor(self) -> Number {
        calc::value(self.factor).expect("a sum in the table")
    }
    fn zero(self) -> Number {
        ZERO.iter().find(|z| z.0 == self.name).map_or(Number::whole(0), |z| calc::value(z.1).expect("a sum in the table"))
    }
}

/// An amount in the first unit of its kind, and the unit it was written with. "5 ft 3 in" is one amount.
fn amount(text: &str, depth: usize) -> Option<(Number, Unit)> {
    let text = text.trim();
    let starts = text.char_indices().map(|(i, _)| i).filter(|i| text.len() - i <= 30);
    let (unit, rest) = starts.filter_map(|i| Some((unit(text[i..].trim())?, text[..i].trim_end()))).find(|(_, rest)| {
        // "5 km": a unit follows a number and isn't the end of a longer word.
        rest.ends_with(|c: char| c.is_ascii_digit() || matches!(c, ')' | '.' | '²' | '³' | '!'))
    })?;
    let digits = rest.trim_end_matches(|c: char| c.is_ascii_digit() || matches!(c, '.' | ',')).len();
    let before = rest[..digits].trim_end();
    let sized = |n: Number| n.mul(unit.factor())?.add(unit.zero());
    if before.ends_with(char::is_alphabetic) || before.ends_with(['\'', '′', '’']) {
        // Another one in front of it, or a sum: "5 x 3 km".
        let before = before.strip_suffix("and").unwrap_or(before);
        if depth < 4
            && let Some((more, first)) = amount(before, depth + 1)
        {
            let smaller = first.kind == unit.kind && unit.kind != "Temperature" && first.factor().to_f64() > unit.factor().to_f64();
            return if smaller { Some((more.add(sized(calc::value(&rest[digits..])?)?)?, first)) } else { None };
        }
    }
    Some((sized(calc::value(rest)?)?, unit))
}

pub struct Converted {
    /// "160.02"
    pub number: String,
    pub unit: &'static str,
    pub about: String,
}

impl Converted {
    pub fn shown(&self) -> String {
        self.with(&grouped(&self.number))
    }
    pub fn with(&self, number: &str) -> String {
        format!("{number}{}{}", if self.unit == "°" { "" } else { " " }, self.unit)
    }
}

/// None when the line doesn't ask for this, an error when the two units don't measure the same.
pub fn convert(line: &str) -> Option<Result<Converted, String>> {
    if line.len() > 200 {
        return None;
    }
    // From the right, because "in" is also a unit: "3 in in cm".
    let lower = line.to_ascii_lowercase();
    let splits = lower.char_indices().rev().filter_map(|(i, _)| {
        let word = [" to ", " in ", " into ", " as ", " = "].iter().find(|w| lower[i..].starts_with(**w))?;
        Some((&line[..i], line[i + word.len()..].trim()))
    });
    let (target, (from, to)) = splits.filter_map(|(left, right)| Some((unit(right)?, amount(left, 0)?))).next()?;
    if to.kind != target.kind {
        return Some(Err(format!(
            "{} can't be turned into {}: one is {}, the other {}",
            to.name,
            target.name,
            to.kind.to_lowercase(),
            target.kind.to_lowercase()
        )));
    }
    let value = from.add(target.zero().neg())?.div(target.factor())?;
    let (number, rounded) = value.short();
    let mut about = target.kind.to_string();
    if let Some(parts) = parts(from.to_f64(), target) {
        about = format!("{parts}, {}", about.to_lowercase());
    }
    if rounded {
        about += ", rounded";
    }
    Some(Ok(Converted { number, unit: target.name, about }))
}

/// 1.75 hours as people say it: "1 h 45 min". None when that adds nothing.
fn parts(value: f64, target: Unit) -> Option<String> {
    let units: &[(&str, f64)] = match target.name {
        "ft" => &[("ft", 0.3048), ("in", 0.0254)],
        "min" => &[("min", 60.0), ("s", 1.0)],
        "h" => &[("h", 3600.0), ("min", 60.0), ("s", 1.0)],
        "d" => &[("d", 86400.0), ("h", 3600.0), ("min", 60.0), ("s", 1.0)],
        _ => return None,
    };
    let smallest = units.last()?.1;
    let mut rest = (value / smallest).round();
    if value <= 0.0 || rest > 1e9 {
        return None;
    }
    let mut out = vec![];
    for (name, size) in units {
        let size = (size / smallest).round();
        let count = (rest / size).floor();
        rest -= count * size;
        if count > 0.0 {
            out.push(format!("{count} {name}"));
        }
    }
    (out.len() > 1).then(|| out.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(line: &str) -> String {
        match convert(line) {
            None => "-".into(),
            Some(Err(e)) => e,
            Some(Ok(c)) => c.shown(),
        }
    }

    #[test]
    fn table_is_sound() {
        let mut seen = std::collections::HashMap::new();
        for (kind, units) in KINDS {
            for (names, factor) in *units {
                assert!(calc::value(factor).is_some_and(|f| f.to_f64() > 0.0), "{names}: {factor}");
                for name in names.split('|') {
                    assert_eq!(seen.insert(name, kind), None, "{name} is there twice");
                    assert_eq!(unit(name).unwrap().name, names.split('|').next().unwrap(), "{name}");
                }
            }
        }
    }

    #[test]
    #[rustfmt::skip]
    fn conversions() {
        for (line, want) in [
            ("5 ft 3 in to cm", "160.02 cm"), ("5'3\" to cm", "160.02 cm"), ("5 feet and 3 inches in cm", "160.02 cm"), ("100 km/h in mph", "62.137119 mph"),
            ("5 mi to km", "8.04672 km"), ("5mi to km", "8.04672 km"), ("3 in in cm", "7.62 cm"), ("10 cm in in", "3.9370079 in"), ("10 cm to inches", "3.9370079 in"),
            ("1 kg in lbs", "2.2046226 lb"), ("150 pounds to kg", "68.0388555 kg"), ("11 stone 4 lb to kg", "71.66759446 kg"), ("1e3 g to kg", "1 kg"),
            ("20 c to f", "68 °F"), ("-40 °C in °F", "-40 °F"), ("100 F to celsius", "37.777778 °C"), ("0 k to c", "-273.15 °C"), ("37.5 degrees celsius to k", "310.65 K"),
            ("1 gallon to litres", "3.785411784 l"), ("1 uk pint in ml", "568.26125 ml"), ("2 cups to ml", "473.176473 ml"), ("1 m3 to l", "1,000 l"),
            ("80 m² to sq ft", "861.11283 ft²"), ("1 acre in square metres", "4,046.8564224 m²"), ("1 h 30 min in s", "5,400 s"), ("90 minutes to hours", "1.5 h"),
            ("3 weeks in days", "21 d"), ("1 GB to GiB", "0.93132257 GiB"), ("1 GiB in MB", "1,073.741824 MB"), ("1 gb in kb", "1,000,000 kB"), ("100 Mb to MB", "12.5 MB"),
            ("100 mbps in MB/s", "12.5 MB/s"), ("8 b in B", "1 B"), ("1 kWh to J", "3,600,000 J"), ("500 kcal in kJ", "2,092 kJ"), ("30 psi to bar", "2.0684272 bar"),
            ("1 atm in torr", "760 Torr"), ("5 x 3 km to m", "15,000 m"), ("180° in rad", "3.1415927 rad"), ("90 deg to rad", "1.5707963 rad"), ("1 turn to degrees", "360°"), ("1 ly in km", "9,460,730,472,581 km"),
            ("(2+3)*2 km to m", "10,000 m"), ("1,500 m to km", "1.5 km"), ("1.5 km to m", "1,500 m"), ("2*3 kg in g", "6,000 g"), ("20 kn in km/h", "37.04 km/h"),
            ("150 hp in kw", "111.85498 kW"), ("1 nm in m", "0.000000001 m"), ("5 nautical miles in km", "9.26 km"), ("5 miles per hour to km/h", "8.04672 km/h"),
            ("3 cubic feet to l", "84.950539776 l"), ("1 light year in ly", "1 ly"),
        ] {
            assert_eq!(answer(line), want, "{line}");
        }
        assert_eq!(answer("5 km to kg"), "km can't be turned into kg: one is length, the other mass");
        for (line, want) in [
            ("160 cm to ft", "5 ft 3 in, length, rounded"),
            ("5000 s in h", "1 h 23 min 20 s, time, rounded"),
            ("90 min in h", "1 h 30 min, time"),
            ("2 ft in ft", "Length"),
        ] {
            assert_eq!(convert(line).unwrap().unwrap().about, want, "{line}");
        }
    }

    #[test]
    fn other_lines_are_no_conversions() {
        for line in [
            "", "to", "in", "5 km", "km to mi", "5 to 6", "5 km to", "5 km to x", "way to go", "log in to x", "5 x to y", "3 in",
            "1.2.3 km to m", "5 in 3 ft to cm", "5 kg 3 cm to g", "monday in 3 weeks", "time in tokyo", "15:00 london in tokyo",
            "firefox in h", "a5 km to m", "20 c 5 f to k", "é to ü",
        ] {
            assert_eq!(answer(line), "-", "{line}");
        }
    }

    #[test]
    fn random_lines() {
        const PIECES: &[&str] = &[
            "5", "3", ".", ",", " ", " ", " to ", " in ", "in", "ft", "'", "\"", "km", "°", "°C", "f", "/", "h", "-", "(", "²", "é",
            "1e300", "0", "month", "and", "mi", "GB", "*",
        ];
        let mut seed = 3u64;
        for _ in 0..30_000 {
            let mut next = |n: usize| {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                (seed >> 33) as usize % n
            };
            let line: String = (0..1 + next(10)).map(|_| PIECES[next(PIECES.len())]).collect();
            if let Some(Ok(c)) = convert(&line) {
                assert!(!c.shown().contains("inf") && !c.shown().contains("NaN"), "{line}: {}", c.shown());
            }
        }
    }
}
