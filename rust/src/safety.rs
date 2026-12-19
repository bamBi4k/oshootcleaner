//! Conservative exclusions shared by automated maintenance operations.

const SENSITIVE_TOKENS: &[&str] = &[
    "bank",
    "banking",
    "sparkasse",
    "volksbank",
    "comdirect",
    "postbank",
    "dkb",
    "ingdiba",
    "targobank",
    "hypovereinsbank",
    "n26",
    "commerzbank",
    "deutschebank",
    "commerzbanking",
    "revolut",
    "bunq",
    "monzo",
    "traderepublic",
    "trade.republic",
    "traders",
    "scalable",
    "scalablecapital",
    "bux",
    "com.bux",
    "robinhood",
    "etoro",
    "degiro",
    "trading212",
    "trading.212",
    "broker",
    "brokerage",
    "trading",
    "invest",
    "wealth",
    "wealthfront",
    "betterment",
    "acorns",
    "m1finance",
    "etf",
    "portfolio",
    "coinbase",
    "binance",
    "kraken",
    "bitpanda",
    "bitstamp",
    "bitcoin",
    "ethereum",
    "crypto",
    "financ",
    "wallet",
    "payment",
    "paypal",
    "venmo",
    "cashapp",
    "stripe",
    "klarna",
    "sofort",
    "mollie",
    "adyen",
    "credit",
    "debit",
    "visa",
    "mastercard",
    "amex",
    "americanexpress",
    "authenticat",
    "otp",
    "totp",
    "2fa",
    "mfa",
    "authy",
    "duo",
    "microsoft.auth",
    "google.android.apps.authenticator",
    "1password",
    "onepassword",
    "bitwarden",
    "lastpass",
    "dashlane",
    "keepass",
    "keeper",
    "nordpass",
    "protonpass",
    "signal",
    "threema",
    "identity",
    "kyc",
    "idauth",
    "postident",
    "elster",
    "bundesid",
    "ausweisapp",
    "com.chase",
    "com.wf.wellsfargomobile",
    "com.bankofamerica",
    "com.citi",
    "com.capitalone",
    "com.discover",
    "com.americanexpress",
    "com.paypal",
    "com.squareup",
    "com.venmo",
];

const EXPLICIT_PACKAGES: &[&str] = &["de.traderepublic.app", "com.example.todo"];

pub fn is_sensitive_package(package_name: &str) -> bool {
    if package_name.trim().is_empty() {
        return false;
    }
    let lower = package_name.to_lowercase();
    EXPLICIT_PACKAGES.contains(&lower.as_str())
        || SENSITIVE_TOKENS.iter().any(|token| lower.contains(token))
}

pub fn is_hidden_path(path: &str) -> bool {
    path.replace('\\', "/")
        .split('/')
        .any(|part| part.len() > 1 && part.starts_with('.'))
}

pub fn is_download_path(path: &str) -> bool {
    let normalized = path.replace('\\', "/").trim_end_matches('/').to_lowercase();
    normalized == "download"
        || normalized.starts_with("download/")
        || normalized.contains("/download/")
}

pub fn is_system_path(location: &str) -> bool {
    let p = format!(
        "/{}/",
        location.to_lowercase().replace('\\', "/").trim_matches('/')
    );
    [
        "/samsung/music/",
        "/ringtones/",
        "/notifications/",
        "/alarms/",
        "/system/",
        "/android/data/",
        "/android/obb/",
        "/android/media/",
        "/games/",
        "/data files/",
        "/preload",
        "/oem/",
    ]
    .iter()
    .any(|segment| p.contains(segment))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sensitive_apps_are_excluded_conservatively() {
        for package in [
            "de.traderepublic.app",
            "com.example.wallet",
            "com.sparkasse.mobile",
            "com.google.android.apps.authenticator2",
            "com.bitwarden",
        ] {
            assert!(is_sensitive_package(package), "{package}");
        }
        assert!(!is_sensitive_package("com.example.photoeditor"));
    }

    #[test]
    fn path_exclusions_match_android_scanner() {
        assert!(is_hidden_path("Pictures/.thumbnails/"));
        assert!(is_download_path("Download/old/file.zip"));
        assert!(is_system_path("external_primary/Android/media/com.example"));
        assert!(!is_system_path("DCIM/Camera"));
    }
}
