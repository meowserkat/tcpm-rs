//! Twitch endpoints, client identifiers and persisted GraphQL operation hashes.

pub const URL: &str = "https://www.twitch.tv";
pub const IRC_HOST: &str = "irc.chat.twitch.tv";
pub const IRC_PORT: u16 = 6667;
pub const PUBSUB_URL: &str = "wss://pubsub-edge.twitch.tv/v1";
pub const GQL_URL: &str = "https://gql.twitch.tv/gql";

/// Android TV client id (the one that supports the device-code login flow).
pub const CLIENT_ID: &str = "ue6666qo983tsx6so1t0vnawi233wa";
/// Public Twitch web client id (accepts plain GQL queries without login).
pub const WEB_CLIENT_ID: &str = "kimne78kx3ncx6brgo4mv6wki5h1ko";
pub const CLIENT_VERSION: &str = "ef928475-9403-42f2-8a34-55784bd08e16";
/// Tag id Twitch uses for "Drops Enabled".
pub const DROP_ID: &str = "c2542d6d-cd10-4532-919b-3d19f30a768b";

pub const USER_AGENT_TV: &str =
    "Mozilla/5.0 (Linux; Android 7.1; Smart Box C1) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/108.0.0.0 Safari/537.36";
pub const USER_AGENT_FIREFOX: &str = "Mozilla/5.0 (X11; Linux x86_64; rv:85.0) Gecko/20100101 Firefox/85.0";

pub const OAUTH_SCOPES: &str = "channel_read chat:read user_blocks_edit user_blocks_read user_follows_edit user_read";

/// (operationName, sha256Hash) for persisted GQL queries.
pub mod ops {
    pub type Op = (&'static str, &'static str);
    pub const PLAYBACK_ACCESS_TOKEN: Op =
        ("PlaybackAccessToken", "ed230aa1e33e07eebb8928504583da78a5173989fadfb1ac94be06a04f3cdbe9");
    pub const STREAM_INFO: Op =
        ("VideoPlayerStreamInfoOverlayChannel", "198492e0857f6aedead9665c81c5a06d67b25b58034649687124083ff288597d");
    pub const CLAIM_COMMUNITY_POINTS: Op =
        ("ClaimCommunityPoints", "46aaeebe02c99afdf4fc97c7c0cba964124bf6b0af229395f1f6d1feed05b3d0");
    pub const CLAIM_MOMENT: Op =
        ("CommunityMomentCallout_Claim", "e2d67415aead910f7f9ceb45a77b750a1e1d9622c936d832328a0689e054db62");
    pub const CLAIM_DROP: Op =
        ("DropsPage_ClaimDropRewards", "a455deea71bdc9015b78eb49f4acfbce8baa7ccbedd28e549bb025bd0f751930");
    pub const CHANNEL_POINTS_CONTEXT: Op =
        ("ChannelPointsContext", "7fe050e3761eb2cf258d70ee1a21cbd76fa8cf3d7e7b12fc437e7029d446b5e3");
    pub const JOIN_RAID: Op = ("JoinRaid", "c6a332a86d1087fbbb1a8623aa01bd1313d2386e7c63be60fdb2d1901f01a4ae");
    pub const INVENTORY: Op = ("Inventory", "d86775d0ef16a63a33ad52e80eaff963b2d5b72fada7c991504a57496e1d8e4b");
    pub const MAKE_PREDICTION: Op =
        ("MakePrediction", "b44682ecc88358817009f20e69d75081b1e58825bb40aa53d5dbadcc17c881d8");
    pub const DROPS_DASHBOARD: Op =
        ("ViewerDropsDashboard", "5a4da2ab3d5b47c9f9ce864e727b2cb346af1e3ea8b897fe8f704a97ff017619");
    pub const DROP_CAMPAIGN_DETAILS: Op =
        ("DropCampaignDetails", "f6396f5ffdde867a8f6f6da18286e4baf02e5b98d14689a69b5af320a4c7b7b8");
    pub const AVAILABLE_DROPS: Op =
        ("DropsHighlightService_AvailableDrops", "9a62a09bce5b53e26e64a671e530bc599cb6aab1e5ba3cbd5d85966d3940716f");
    pub const GET_ID_FROM_LOGIN: Op =
        ("GetIDFromLogin", "94e82a7b1e3c21e186daa73ee2afc4b8f23bade1fbbff6fe8ac133f50a2f58ca");
    pub const CHANNEL_FOLLOWS: Op =
        ("ChannelFollows", "eecf815273d3d949e5cf0085cc5084cd8a1b5b7b6f7990cf43cb0beadf546907");
    pub const USER_POINTS_CONTRIBUTION: Op =
        ("UserPointsContribution", "23ff2c2d60708379131178742327ead913b93b1bd6f665517a6d9085b73f661f");
    pub const FOLLOW_USER: Op =
        ("FollowButton_FollowUser", "14319edb840c1dfce880dc64fa28a1f4eb69d821901e9e96eb9610d2e52b54f2");
    pub const UNFOLLOW_USER: Op =
        ("FollowButton_UnfollowUser", "29783a1dac24124e02f7295526241a9f1476cd2f5ce1e394f93ea50c253d8628");
    pub const CONTRIBUTE_COMMUNITY_GOAL: Op =
        ("ContributeCommunityPointsCommunityGoal", "5774f0ea5d89587d73021a2e03c3c44777d903840c608754a1be519f51e37bb6");
}
