// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
@file:Suppress("MaxLineLength", "TooManyFunctions")

package work.mailcraft.android

import uniffi.mailcraft_mobile.AccountSettings
import uniffi.mailcraft_mobile.Core
import uniffi.mailcraft_mobile.CoreException
import uniffi.mailcraft_mobile.DavAccountSettings
import uniffi.mailcraft_mobile.DownloadSettings
import uniffi.mailcraft_mobile.ExchangeAccountSettings
import uniffi.mailcraft_mobile.ImapAccountSettings
import uniffi.mailcraft_mobile.KeepWindow
import uniffi.mailcraft_mobile.LinchangeOutcome
import uniffi.mailcraft_mobile.MailServer
import uniffi.mailcraft_mobile.Permission
import uniffi.mailcraft_mobile.PermissionOutcome
import uniffi.mailcraft_mobile.PermissionState
import uniffi.mailcraft_mobile.SignInOutcome

/** A permission that is asked for by itself, after the owner has been asked, never with a sign-in. */
internal enum class PermissionKind {
    Tasks,
    SharedMail,
    SharedSend,
    ;

    fun label(texts: Texts): String = when (this) {
        Tasks -> texts.t("To Do tasks")
        SharedMail -> texts.t("Shared mailboxes")
        SharedSend -> texts.t("Sending from a shared mailbox")
    }

    /** The question put to the owner, in plain words. */
    fun question(texts: Texts): String = when (this) {
        Tasks -> texts.t("Keep your To Do tasks in step?")
        SharedMail -> texts.t("Open shared mailboxes?")
        SharedSend -> texts.t("Send from shared mailboxes?")
    }

    /** What saying yes lets MailCraft do, and what it costs. */
    fun explanation(texts: Texts): String = when (this) {
        Tasks -> texts.t("UltraGPWare will read and change your Microsoft To Do lists and tasks. Microsoft's page opens in your browser to ask you. Until you say yes, your tasks stay on this phone.")
        SharedMail -> texts.t("UltraGPWare will read and change the shared mailboxes you have access to. Microsoft's page opens in your browser to ask you.")
        SharedSend -> texts.t("UltraGPWare will send mail from a shared mailbox, as it or on its behalf. Microsoft's page opens in your browser to ask you.")
    }

    fun toCore(): Permission = when (this) {
        Tasks -> Permission.TASKS
        SharedMail -> Permission.SHARED_MAIL
        SharedSend -> Permission.SHARED_SEND
    }

    companion object {
        fun of(permission: Permission): PermissionKind = when (permission) {
            Permission.TASKS -> Tasks
            Permission.SHARED_MAIL -> SharedMail
            Permission.SHARED_SEND -> SharedSend
        }
    }
}

/** How far back a new account's mail is kept on the phone, in the steps Add Account offers. */
internal enum class KeepSpan {
    Week1,
    Weeks2,
    Month1,
    Months3,
    Months6,
    Months12,
    ;

    fun label(texts: Texts): String = when (this) {
        Week1 -> texts.t("1 week")
        Weeks2 -> texts.t("2 weeks")
        Month1 -> texts.t("1 month")
        Months3 -> texts.t("3 months")
        Months6 -> texts.t("6 months")
        Months12 -> texts.t("12 months")
    }

    fun toCore(): KeepWindow = when (this) {
        Week1 -> KeepWindow.WEEK1
        Weeks2 -> KeepWindow.WEEKS2
        Month1 -> KeepWindow.MONTH1
        Months3 -> KeepWindow.MONTHS3
        Months6 -> KeepWindow.MONTHS6
        Months12 -> KeepWindow.MONTHS12
    }
}

/** What the phone keeps of a new account's mail, chosen in Add Account: the core's defaults until the owner changes them. */
internal data class KeepChoice(val span: KeepSpan = KeepSpan.Month1, val storageMb: Long = DEFAULT_STORAGE_MB) {
    fun toCore(): DownloadSettings = DownloadSettings(span.toCore(), storageMb.toULong())

    companion object {
        const val DEFAULT_STORAGE_MB = 500L
        private const val MB_PER_GB = 1024L

        /** The space for mail Add Account offers, in megabytes. */
        val STORAGE_STEPS = listOf(250L, DEFAULT_STORAGE_MB, 1024L, 2048L, 5120L)

        /** A space in words: 500 MB, 2 GB. */
        fun storageLabel(texts: Texts, megabytes: Long): String =
            if (megabytes >= MB_PER_GB && megabytes % MB_PER_GB == 0L) {
                texts.t("{n} GB").replace("{n}", (megabytes / MB_PER_GB).toString())
            } else {
                texts.t("{n} MB").replace("{n}", megabytes.toString())
            }
    }
}

/** Whether an account's sign-in covers a permission, as the Accounts page says it. */
internal enum class PermissionStatus {
    Checking,
    Allowed,
    NotAllowed,
    SignInNeeded,
    Unknown,
}

/** How a sign-in for an account ended, as the screens read it (the core's words, without its types). */
internal sealed interface SignInResult {
    class SignedIn(val account: ULong, val email: String, val name: String) : SignInResult

    data object NeedsApproval : SignInResult

    data object Declined : SignInResult

    data object TimedOut : SignInResult

    data object Cancelled : SignInResult

    data object OrganisationBlocks : SignInResult

    data object NoBrowser : SignInResult

    class Failed(val reason: String) : SignInResult
}

/** How asking for a permission ended. */
internal sealed interface GrantResult {
    data object Granted : GrantResult

    data object NeedsApproval : GrantResult

    data object OrganisationBlocks : GrantResult

    data object NotForThisAccount : GrantResult

    data object Declined : GrantResult

    data object TimedOut : GrantResult

    data object Cancelled : GrantResult

    data object NoBrowser : GrantResult

    class Failed(val reason: String) : GrantResult
}

/** An account the owner has: its settings, and how they are tried and changed. */
internal interface AccountSettingsApi {
    /** An account's settings, for the Edit form (never its password). */
    suspend fun settings(account: ULong): AccountSettings

    /** Tries an IMAP account's servers and password before it is added or changed. */
    suspend fun checkImap(settings: ImapAccountSettings)

    /** Changes an IMAP account's settings; an empty password keeps the one it has. */
    suspend fun editImap(account: ULong, settings: ImapAccountSettings)

    /** Changes an Exchange server account's settings; an empty password keeps the one it has. */
    suspend fun editExchange(account: ULong, settings: ExchangeAccountSettings)
}

/** What the screens ask of the core about accounts: one seam, so that they run without the library. */
internal interface AccountsApi : AccountSettingsApi {
    /** Signs in to add an account; [keep] is what the phone keeps of a new account's mail. */
    suspend fun signIn(email: String, keep: KeepChoice): SignInResult

    /** Adds an account that signs in with a password (IMAP to read, SMTP to send): its id. */
    suspend fun addImap(settings: ImapAccountSettings): ULong

    /** Adds an Exchange server account (Exchange Web Services): its id. */
    suspend fun addExchange(settings: ExchangeAccountSettings): ULong

    /** Obtains a Linchange application password on the server's own page, and adds the account. */
    suspend fun addLinchange(email: String, displayName: String, server: String, description: String): LinchangeResult =
        LinchangeResult.Failed("This build can't sign in to Linchange.")

    /** Calls off the Linchange approval that is open, if one is. */
    fun cancelLinchange() {}

    /** Adds a CalDAV and CardDAV account: calendars and address books alone. */
    suspend fun addDav(settings: DavAccountSettings): ULong

    /** Changes a CalDAV and CardDAV account's settings. */
    suspend fun editDav(account: ULong, settings: DavAccountSettings)

    suspend fun grant(account: ULong, permission: PermissionKind): GrantResult

    suspend fun status(account: ULong, permission: PermissionKind): PermissionStatus

    /** Removes the account and its sign-in; true when it is gone. */
    suspend fun remove(account: ULong): Boolean

    /** The address of Microsoft's page where an administrator approves MailCraft, or null. */
    fun approvalLink(email: String): String?

    fun cancel()
}

/** How adding a Linchange account ended, as the screens read it. */
internal sealed interface LinchangeResult {
    class SignedIn(val account: ULong, val email: String, val name: String) : LinchangeResult

    data object Cancelled : LinchangeResult

    data object TimedOut : LinchangeResult

    data object NoBrowser : LinchangeResult

    class Failed(val reason: String) : LinchangeResult
}

/** Which field of the Linchange form was changed. */
internal enum class LinchangeField {
    Email,
    DisplayName,
    Server,
}

/** Which field of the CalDAV and CardDAV form was changed. */
internal enum class DavField {
    Email,
    DisplayName,
    Username,
    Password,
    CalendarHome,
    ContactHome,
}

/** [AccountsApi] over the Rust core. What it hands the screens carries no token: the core keeps those. */
internal class CoreAccounts(private val core: Core, private val handback: SignInHandback) : AccountsApi {
    override suspend fun signIn(email: String, keep: KeepChoice): SignInResult {
        // (If the system closes the app while the page is open, the next start knows this was under way.)
        // One at a time: a second is refused here and leaves the first's hand-back as it is.
        val ticket = handback.begin(email) ?: return SignInResult.Failed("")
        return try {
            when (val outcome = core.signInMicrosoft(email, keep.toCore())) {
                is SignInOutcome.SignedIn -> SignInResult.SignedIn(outcome.account, outcome.email, outcome.name)
                is SignInOutcome.NeedsApproval -> SignInResult.NeedsApproval
                is SignInOutcome.Declined -> SignInResult.Declined
                is SignInOutcome.TimedOut -> SignInResult.TimedOut
                is SignInOutcome.Cancelled -> SignInResult.Cancelled
                is SignInOutcome.OrganisationBlocks -> SignInResult.OrganisationBlocks
                is SignInOutcome.NoBrowser -> SignInResult.NoBrowser
                is SignInOutcome.Failed -> SignInResult.Failed(outcome.reason)
            }
        } catch (_: CoreException) {
            SignInResult.Failed("")
        } finally {
            handback.end(ticket)
        }
    }

    override suspend fun addImap(settings: ImapAccountSettings): ULong = core.addImapAccount(settings)

    override suspend fun addExchange(settings: ExchangeAccountSettings): ULong = core.addExchangeAccount(settings)

    override suspend fun addDav(settings: DavAccountSettings): ULong = core.addDavAccount(settings)

    override suspend fun editDav(account: ULong, settings: DavAccountSettings) = core.editDavAccount(account, settings)

    override suspend fun addLinchange(email: String, displayName: String, server: String, description: String): LinchangeResult =
        try {
            when (val outcome = core.addLinchangeAccount(email, displayName, server, description)) {
                is LinchangeOutcome.SignedIn -> LinchangeResult.SignedIn(outcome.account, outcome.email, outcome.name)
                LinchangeOutcome.Cancelled -> LinchangeResult.Cancelled
                LinchangeOutcome.TimedOut -> LinchangeResult.TimedOut
                LinchangeOutcome.NoBrowser -> LinchangeResult.NoBrowser
                is LinchangeOutcome.Failed -> LinchangeResult.Failed(outcome.reason)
            }
        } catch (_: CoreException) {
            LinchangeResult.Failed("")
        }

    override fun cancelLinchange() = core.cancelLinchangeSignIn()

    override suspend fun settings(account: ULong): AccountSettings = core.accountSettings(account)

    override suspend fun checkImap(settings: ImapAccountSettings) = core.checkImapAccount(settings)

    override suspend fun editImap(account: ULong, settings: ImapAccountSettings) = core.editImapAccount(account, settings)

    override suspend fun editExchange(account: ULong, settings: ExchangeAccountSettings) = core.editExchangeAccount(account, settings)

    override suspend fun grant(account: ULong, permission: PermissionKind): GrantResult {
        val ticket = handback.begin() ?: return GrantResult.Failed("")
        return try {
            when (val outcome = core.grantPermission(account, permission.toCore())) {
                is PermissionOutcome.Granted -> GrantResult.Granted
                is PermissionOutcome.NeedsApproval -> GrantResult.NeedsApproval
                is PermissionOutcome.OrganisationBlocks -> GrantResult.OrganisationBlocks
                is PermissionOutcome.NotForThisAccount -> GrantResult.NotForThisAccount
                is PermissionOutcome.Declined -> GrantResult.Declined
                is PermissionOutcome.TimedOut -> GrantResult.TimedOut
                is PermissionOutcome.Cancelled -> GrantResult.Cancelled
                is PermissionOutcome.NoBrowser -> GrantResult.NoBrowser
                is PermissionOutcome.Failed -> GrantResult.Failed(outcome.reason)
            }
        } catch (_: CoreException) {
            GrantResult.Failed("")
        } finally {
            handback.end(ticket)
        }
    }

    override suspend fun status(account: ULong, permission: PermissionKind): PermissionStatus =
        try {
            when (core.permissionState(account, permission.toCore())) {
                PermissionState.ALLOWED -> PermissionStatus.Allowed
                PermissionState.NOT_ALLOWED -> PermissionStatus.NotAllowed
                PermissionState.SIGN_IN_NEEDED -> PermissionStatus.SignInNeeded
                PermissionState.UNKNOWN -> PermissionStatus.Unknown
            }
        } catch (_: CoreException) {
            PermissionStatus.Unknown
        }

    override suspend fun remove(account: ULong): Boolean =
        try {
            core.removeAccount(account)
            true
        } catch (_: CoreException) {
            false
        }

    override fun approvalLink(email: String): String? =
        try {
            core.adminApprovalLink(email)
        } catch (_: CoreException) {
            null
        }

    override fun cancel() = core.cancelSignIn()
}

/** Why a sign-in that brought no account is shown as a notice on the form. */
internal sealed interface Notice {
    data object Declined : Notice

    data object TimedOut : Notice

    data object Cancelled : Notice

    data object OrganisationBlocks : Notice

    data object NoBrowser : Notice

    class Failed(val reason: String) : Notice

    /** The notice in plain words; what a person can do next is in it. */
    fun text(texts: Texts): String = when (this) {
        Declined -> texts.t("Microsoft's page came back without signing you in. You can try again.")
        TimedOut -> texts.t("Nothing came back from Microsoft's sign-in page. It may have been closed, or left open too long. You can try again.")
        Cancelled -> texts.t("The sign-in was cancelled.")
        OrganisationBlocks -> texts.t("Your organisation's rules (Conditional Access) don't allow UltraGPWare to sign you in on this phone. This is your organisation's policy, not a fault in UltraGPWare or in your phone. Ask the people who run your organisation's mail whether sign-in from this kind of app can be allowed.")
        NoBrowser -> texts.t("UltraGPWare couldn't open a browser for Microsoft's page. Install or enable a browser, then try again.")
        is Failed -> texts.t("The sign-in didn't go through.") + reason.takeIf { it.isNotBlank() }?.let { "\n$it" }.orEmpty()
    }
}

/** What the Add Account screen is showing. */
internal sealed interface AddAccountState {
    /** The form: the address typed (it is only a hint for Microsoft's page), and why the last try ended. */
    data class Form(val email: String = "", val notice: Notice? = null, val keep: KeepChoice = KeepChoice()) : AddAccountState

    /** A mail server that signs in with a password (IMAP to read, SMTP to send): the form, and why the last try ended. */
    data class Imap(
        val email: String = "",
        val displayName: String = "",
        val username: String = "",
        val password: String = "",
        val incomingHost: String = "",
        val incomingPort: String = "993",
        val incomingTls: Boolean = true,
        val outgoingHost: String = "",
        val outgoingPort: String = "587",
        val outgoingTls: Boolean = false,
        val notice: Notice? = null,
        val working: Boolean = false,
        /** The account this form edits; null when it adds one. */
        val editing: ULong? = null,
    ) : AddAccountState

    /** An Exchange server account (Exchange Web Services): the form, and why the last try ended. */
    data class Exchange(
        val email: String = "",
        val displayName: String = "",
        val username: String = "",
        val password: String = "",
        val url: String = "",
        val notice: Notice? = null,
        val working: Boolean = false,
        /** The account this form edits; null when it adds one. */
        val editing: ULong? = null,
    ) : AddAccountState

    /**
     * A Linchange account: the form, and the wait while the owner approves MailCraft on the
     * server's own page in the browser (the account password and its second factor are typed
     * there, never here). [server] is the server as typed; empty means the address's domain.
     */
    data class Linchange(
        val email: String = "",
        val displayName: String = "",
        val server: String = "",
        val notice: Notice? = null,
        val working: Boolean = false,
    ) : AddAccountState

    /** Calendars and address books alone, over CalDAV and CardDAV: the form, and why the last try ended. */
    data class Dav(
        /** What the account is called: an address, or any other name that isn't empty. */
        val email: String = "",
        val displayName: String = "",
        val username: String = "",
        val password: String = "",
        val calendarHome: String = "",
        val contactHome: String = "",
        /** The rest of the homes, kept as they were: a phone's form shows the first of each kind. */
        val otherCalendarHomes: List<String> = emptyList(),
        val otherContactHomes: List<String> = emptyList(),
        val notice: Notice? = null,
        val working: Boolean = false,
        /** The account this form edits; null when it adds one. */
        val editing: ULong? = null,
    ) : AddAccountState

    /** Microsoft's page is open in the browser and the app waits for it. */
    data class Waiting(val email: String, val keep: KeepChoice = KeepChoice()) : AddAccountState

    /** An administrator has to approve MailCraft first: what to do next. */
    data class Approval(val email: String, val link: String?, val copied: Boolean = false, val keep: KeepChoice = KeepChoice()) : AddAccountState

    /** An account is in: the screen closes. */
    data class Done(val account: ULong) : AddAccountState
}

/** The screen after a sign-in ended with [result]; [link] is the page for an administrator. */
internal fun afterSignIn(email: String, result: SignInResult, link: String?, keep: KeepChoice = KeepChoice()): AddAccountState = when (result) {
    is SignInResult.SignedIn -> AddAccountState.Done(result.account)
    SignInResult.NeedsApproval -> AddAccountState.Approval(email, link, keep = keep)
    SignInResult.Declined -> AddAccountState.Form(email, Notice.Declined, keep)
    SignInResult.TimedOut -> AddAccountState.Form(email, Notice.TimedOut, keep)
    SignInResult.Cancelled -> AddAccountState.Form(email, Notice.Cancelled, keep)
    SignInResult.OrganisationBlocks -> AddAccountState.Form(email, Notice.OrganisationBlocks, keep)
    SignInResult.NoBrowser -> AddAccountState.Form(email, Notice.NoBrowser, keep)
    is SignInResult.Failed -> AddAccountState.Form(email, Notice.Failed(result.reason), keep)
}

/** What the owner is told when asking for a permission ended with [result]; null for a yes or a call off. */
internal fun grantNotice(texts: Texts, result: GrantResult): String? = when (result) {
    GrantResult.Granted, GrantResult.Cancelled -> null
    GrantResult.NeedsApproval -> texts.t("Your organisation needs an administrator to approve this first. Ask your administrator, then try again.")
    GrantResult.OrganisationBlocks -> texts.t("Your organisation's rules don't allow this for your account. This is your organisation's policy, not a fault in UltraGPWare.")
    GrantResult.NotForThisAccount -> texts.t("Microsoft doesn't offer this for this kind of account.")
    GrantResult.Declined -> texts.t("Microsoft's page came back without giving it. You can try again.")
    GrantResult.TimedOut -> texts.t("Nothing came back from Microsoft's page. You can try again.")
    GrantResult.NoBrowser -> texts.t("UltraGPWare couldn't open a browser for Microsoft's page.")
    is GrantResult.Failed -> texts.t("That didn't go through.") + result.reason.takeIf { it.isNotBlank() }?.let { "\n$it" }.orEmpty()
}

/** One line for the Accounts page: where a permission stands. */
internal fun statusText(texts: Texts, status: PermissionStatus): String = when (status) {
    PermissionStatus.Checking -> texts.t("Checking…")
    PermissionStatus.Allowed -> texts.t("Allowed")
    PermissionStatus.NotAllowed -> texts.t("Not allowed yet")
    PermissionStatus.SignInNeeded -> texts.t("Sign in again first")
    PermissionStatus.Unknown -> texts.t("Couldn't check")
}

/**
 * The message the owner passes on to an administrator, around the address of Microsoft's page. It says
 * what the program is, what is asked, and what the administrator will see; nothing of the owner is in it.
 */
internal fun adminMessage(texts: Texts, link: String): String =
    texts.t(
        "Hello,\n\nI would like to use UltraGPWare with my work account. UltraGPWare is an open-source mail and calendar program that runs on my own phone. Our organisation lets only an administrator approve a new program, so it needs your approval once, for the whole organisation. Microsoft's page for that is here:\n\n{link}\n\nAfter you approve, your browser may show a page that can't be reached. That is expected: it is an address on your own computer, where nothing is listening, and the approval has been given by then.\n\nThank you",
    ).replace("{link}", link)

/** One permission question waiting for the owner's answer. */
internal data class PermissionAsk(val account: ULong, val permission: PermissionKind)

/** Where a permission question has got to. */
internal sealed interface QuestionState {
    val ask: PermissionAsk

    /** The question is on screen. */
    data class Asking(override val ask: PermissionAsk) : QuestionState

    /** The owner said yes and Microsoft's page is open in the browser. */
    data class Waiting(override val ask: PermissionAsk) : QuestionState

    /** It didn't end in a yes: [text] says why and what to do. */
    data class Told(override val ask: PermissionAsk, val text: String) : QuestionState
}

/** Which permission of which account a status is for. */
internal data class StatusKey(val account: ULong, val permission: PermissionKind)

/** Everything the account screens draw that isn't the list of accounts. */
internal data class AccountsUi(
    val add: AddAccountState = AddAccountState.Form(),
    val statuses: Map<StatusKey, PermissionStatus> = emptyMap(),
    val question: QuestionState? = null,
    /** The account the owner is asked to confirm removing. */
    val removing: AccountItem? = null,
    /** The last try at removing it failed: the account is still there. */
    val removeFailed: Boolean = false,
    /** The kept mailbox could be neither read nor put aside, so nothing is saved this session. */
    val savingOff: Boolean = false,
    /** The last save failed: the latest changes are in memory only, and the app tries again. */
    val saveFailed: Boolean = false,
    /** A sign-in was lost to the system closing the app: the address it was for ("" if unknown). */
    val interrupted: String? = null,
)

/** What the account screens ask of the app: one entry for each thing the owner can do there. */
/** Which field of the mail-server form was changed. */
internal enum class ImapField {
    Email,
    DisplayName,
    Username,
    Password,
    IncomingHost,
    IncomingPort,
    OutgoingHost,
    OutgoingPort,
    ;

    fun label(texts: Texts): String = when (this) {
        Email -> texts.t("Email address")
        DisplayName -> texts.t("Name (optional)")
        Username -> texts.t("User name (optional)")
        Password -> texts.t("Password")
        IncomingHost -> texts.t("Incoming server")
        IncomingPort -> texts.t("Port")
        OutgoingHost -> texts.t("Outgoing server")
        OutgoingPort -> texts.t("Port")
    }
}

/** Which field of the Exchange form was changed. */
internal enum class ExchangeField {
    Email,
    DisplayName,
    Username,
    Password,
    Url,
}

@Suppress("LongParameterList")
internal class AccountActions(
    val onEmail: (String) -> Unit = {},
    /** How far back, and how much space, the phone keeps of the new account's mail. */
    val onKeepSpan: (KeepSpan) -> Unit = {},
    val onStorage: (Long) -> Unit = {},
    val onSignIn: () -> Unit = {},
    val onCancelSignIn: () -> Unit = {},
    val onCopyMessage: (String) -> Unit = {},
    /** Leaves Add Account: the form is as new the next time. */
    val onLeaveAdd: () -> Unit = {},
    /** Opens the form for a mail server that signs in with a password (IMAP). */
    val onChooseImap: () -> Unit = {},
    val onImapField: (ImapField, String) -> Unit = { _, _ -> },
    val onImapIncomingTls: (Boolean) -> Unit = {},
    val onImapOutgoingTls: (Boolean) -> Unit = {},
    val onAddImap: () -> Unit = {},
    /** Opens the form for an Exchange server account. */
    val onChooseExchange: () -> Unit = {},
    /** Opens the form for a Linchange account. */
    val onChooseLinchange: () -> Unit = {},
    val onLinchangeField: (LinchangeField, String) -> Unit = { _, _ -> },
    /** Asks Linchange's page for an application password and adds the account. */
    val onAddLinchange: () -> Unit = {},
    /** Calls off the Linchange approval that is open. */
    val onCancelLinchange: () -> Unit = {},
    /** Opens the form for calendars and address books alone (CalDAV and CardDAV). */
    val onChooseDav: () -> Unit = {},
    val onDavField: (DavField, String) -> Unit = { _, _ -> },
    val onAddDav: () -> Unit = {},
    /** Opens the form for an account the owner has, to change its settings. */
    val onEditAccount: (AccountItem) -> Unit = {},
    val onExchangeField: (ExchangeField, String) -> Unit = { _, _ -> },
    val onAddExchange: () -> Unit = {},
    /** A sign-in again for an account the owner has; the address is the form's hint. */
    val onSignInAgain: (AccountItem) -> Unit = {},
    val onAsk: (AccountItem, PermissionKind) -> Unit = { _, _ -> },
    val onAllow: () -> Unit = {},
    val onNotNow: () -> Unit = {},
    val onCancelGrant: () -> Unit = {},
    val onRemoveAsk: (AccountItem) -> Unit = {},
    val onRemove: () -> Unit = {},
    val onRemoveCancel: () -> Unit = {},
    /** The Accounts page is on screen with these accounts: where each permission stands is asked. */
    val onShown: (List<AccountItem>) -> Unit = {},
    /** The interrupted sign-in is tried again: Add Account opens with its address. */
    val onRestartInterrupted: () -> Unit = {},
    val onDismissInterrupted: () -> Unit = {},
    /** Tries the failed save of the mailbox again now. */
    val onRetrySave: () -> Unit = {},
)
