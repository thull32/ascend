use std::time::Duration;
use tokio::time::sleep;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier {
    Free,
    Pro,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub user_id: u64,
    pub tier: Tier,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Dashboard {
    pub profile: Profile,
    pub orders: Vec<u64>,
    pub offers: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum FetchError {
    NoSuchUser(u64),
    OrdersUnavailable,
}

/// The profile service answers in 100 ms. User 0 does not exist.
pub async fn fetch_profile(user_id: u64) -> Result<Profile, FetchError> {
    sleep(Duration::from_millis(100)).await;
    if user_id == 0 {
        return Err(FetchError::NoSuchUser(user_id));
    }
    let tier = if user_id.is_multiple_of(2) {
        Tier::Pro
    } else {
        Tier::Free
    };
    Ok(Profile { user_id, tier })
}

/// The order history takes 150 ms. It is down for user 13.
pub async fn fetch_orders(user_id: u64) -> Result<Vec<u64>, FetchError> {
    sleep(Duration::from_millis(150)).await;
    if user_id == 13 {
        return Err(FetchError::OrdersUnavailable);
    }
    Ok(vec![user_id * 100 + 1, user_id * 100 + 2])
}

/// The offers service takes 30 ms and needs the user's tier.
pub async fn fetch_offers(tier: Tier) -> Vec<String> {
    sleep(Duration::from_millis(30)).await;
    match tier {
        Tier::Free => vec!["upgrade-to-pro".to_string()],
        Tier::Pro => vec!["annual-discount".to_string()],
    }
}

pub async fn dashboard(user_id: u64) -> Result<Dashboard, FetchError> {
    // Offers need the profile, so they chain after it; orders need nothing,
    // so they run beside that whole chain.
    let profile_and_offers = async {
        let profile = fetch_profile(user_id).await?;
        let offers = fetch_offers(profile.tier).await;
        Ok((profile, offers))
    };
    let ((profile, offers), orders) = tokio::try_join!(profile_and_offers, fetch_orders(user_id))?;
    Ok(Dashboard {
        profile,
        orders,
        offers,
    })
}
