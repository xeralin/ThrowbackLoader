use core::ffi::c_char;

use common::config;

common::exports!(i32 {
    UPC_AchievementImageFree => 0,
    UPC_AchievementImageGet => 0,
    UPC_AchievementListFree => 0,
    UPC_AchievementUnlock => 0,

    UPC_FriendAdd => 0,
    UPC_FriendCheck => 0,
    UPC_FriendCheck_Extended => 0,
    UPC_FriendListFree => 0,
    UPC_FriendListGet => -13,
    UPC_FriendRemove => 0,

    UPC_InstallChunksOrderUpdate => 0,
    UPC_InstallChunksOrderUpdate_Extended => 0,
    UPC_InstallChunksPresenceCheck => 0,

    UPC_MultiplayerInvite => 0,
    UPC_MultiplayerInviteAnswer => 0,
    UPC_MultiplayerSessionClear => 0,
    UPC_MultiplayerSessionClear_Extended => 0,
    UPC_MultiplayerSessionFree => 0,
    UPC_MultiplayerSessionGet => 0,
    UPC_MultiplayerSessionSet => 0,
    UPC_MultiplayerSessionSet_Extended => 0,

    UPC_OverlayBrowserUrlShow => -13,
    UPC_OverlayFriendInvitationShow => 0,
    UPC_OverlayFriendInvitationShow_Extended => 0,
    UPC_OverlayFriendSelectionFree => 0,
    UPC_OverlayFriendSelectionShow => 0,
    UPC_OverlayMicroAppShow => 0,
    UPC_OverlayNotificationShow => 0,
    UPC_OverlayNotificationShow_Extended => 0,
    UPC_OverlayShow => 0,

    UPC_ProductConsume => 0,
    UPC_ProductConsumeSignatureFree => 0,

    UPC_StoreCheckout => 0,
    UPC_StoreLanguageSet => 0,
    UPC_StorePartnerGet => 0,
    UPC_StorePartnerGet_Extended => 0,
    UPC_StoreProductDetailsShow => 0,
    UPC_StoreProductListFree => 0,
    UPC_StoreProductListGet => 0,
    UPC_StoreProductsShow => 0,

    UPC_StreamingCurrentUserCountryFree => 0,
    UPC_StreamingCurrentUserCountryGet => 0,
    UPC_StreamingDeviceTypeGet => 0,
    UPC_StreamingInputGamepadTypeGet => 0,
    UPC_StreamingInputTypeGet => 0,
    UPC_StreamingNetworkDelayForInputGet => 0,
    UPC_StreamingNetworkDelayForVideoGet => 0,
    UPC_StreamingNetworkDelayRoundtripGet => 0,
    UPC_StreamingResolutionFree => 0,
    UPC_StreamingResolutionGet => 0,
    UPC_StreamingTypeGet => 0,

    UPC_AvatarFree => 0,
    UPC_AvatarGet => 0,
    UPC_BlacklistAdd => 0,
    UPC_BlacklistHas => 0,
    UPC_BlacklistHas_Extended => 0,
    UPC_EventNextPeek => 0,
    UPC_EventNextPoll => -6,
    UPC_EventRegisterHandler => 0,
    UPC_EventUnregisterHandler => 0,
    UPC_LaunchApp => 0,
    UPC_RichPresenceSet => 0,
    UPC_RichPresenceSet_Extended => 0,
    UPC_ShowBrowserUrl => 0,
    UPC_UserAccountCountryGet => 0,
    UPC_UserFree => 0,
    UPC_UserGet => 0,
    UPC_UserPlayedWithAdd => 0,
    UPC_UserPlayedWithAdd_Extended => 0,
});

common::exports!(*const c_char {
    UPC_EmailGet => config::EMAIL.as_ptr(),
    UPC_IdGet => config::user_id(),
    UPC_InstallLanguageGet => config::LANGUAGE.as_ptr(),
    UPC_NameGet => config::username(),
    UPC_TicketGet => config::TICKET.as_ptr(),
});

common::exports!(bool {
    UPC_StoreIsEnabled => false,
});

common::exports!(() {
    UPC_Cancel => (),
    UPC_Uninit => common::arm_quit_guard(),
});
