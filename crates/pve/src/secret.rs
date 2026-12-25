use zeroize::Zeroizing;

use crate::Error;

const MAX_TOKEN: usize = 512;

/// Token API. Celowo bez `Debug`, `Display`, `Serialize` i `Clone`.
pub struct Token(Zeroizing<String>);

impl Token {
    /// `użytkownik@realm!nazwa=sekret`, tylko widoczne ASCII (trafia do nagłówka).
    pub fn parse(text: String) -> Result<Token, Error> {
        let text = Zeroizing::new(text);
        let shape = text.len() <= MAX_TOKEN
            && text.bytes().all(|b| b.is_ascii_graphic())
            && text.split_once('=').is_some_and(|(id, secret)| {
                !secret.is_empty()
                    && id.split_once('!').is_some_and(|(user, name)| {
                        !name.is_empty() && user.contains('@') && !user.starts_with('@')
                    })
            });
        if shape {
            Ok(Token(text))
        } else {
            Err(Error::BadToken)
        }
    }

    /// Tylko do nagłówka `Authorization` i pęku kluczy.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

/// Długość hasła w znakach.
const PASSWORD: std::ops::RangeInclusive<usize> = 5..=128;

/// Hasło nowego kontenera. Celowo bez `Debug`, `Display`, `Serialize` i `Clone`.
pub struct Password(Zeroizing<String>);

impl Password {
    /// 5–128 znaków, bez sterujących.
    pub fn parse(text: String) -> Result<Password, Error> {
        let text = Zeroizing::new(text);
        if PASSWORD.contains(&text.chars().count()) && !text.chars().any(char::is_control) {
            Ok(Password(text))
        } else {
            Err(Error::BadPassword)
        }
    }

    /// Tylko do treści zapytania tworzącego.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_shape() {
        assert!(Password::parse("tajne hasło".into()).is_ok());
        for bad in ["", "abcd", "abcde\n", &"a".repeat(129)] {
            assert!(Password::parse(bad.into()).is_err(), "{}", bad.len());
        }
    }

    #[test]
    fn shape() {
        assert!(Token::parse("zygzak@pve!app=1234-abcd".into()).is_ok());
        for bad in ["", "a@pve!n=", "a@pve=x", "@pve!n=x", "a@pve!n=x y"] {
            assert!(Token::parse(bad.into()).is_err(), "{bad}");
        }
    }
}
