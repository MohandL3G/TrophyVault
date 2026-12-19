/**
 * TrophyVault Web Showcase - Main Application Entrypoint
 * Multi-user minimal dashboard, first-time setup wizard, and settings control center.
 */

import {
  TrophyVaultApi,
  formatPlaytime,
  getOvrTier,
  normalizePlatform,
  generateFallbackBanner,
  cleanGameTitle,
  sanitizeHttpUrl
} from './api.js?v=0.4.0';

const PREFS_STORAGE_KEY = 'trophyvault_web_settings';

function formatTrophyUnlockTime(ts) {
  if (!ts) return null;
  let dateObj = null;
  if (typeof ts === 'number') {
    if (ts <= 0) return null;
    dateObj = new Date(ts > 1e11 ? ts : ts * 1000);
  } else if (typeof ts === 'string') {
    const trimmed = ts.trim();
    if (!trimmed) return null;
    const num = Number(trimmed);
    if (!isNaN(num)) {
      if (num <= 0) return null;
      dateObj = new Date(num > 1e11 ? num : num * 1000);
    } else {
      dateObj = new Date(trimmed);
    }
  }
  if (!dateObj || isNaN(dateObj.getTime())) return null;
  return dateObj.toLocaleDateString(undefined, { year: 'numeric', month: 'short', day: 'numeric' });
}

function parseViewedUsernameFromLocation() {
  const pathMatch = window.location.pathname.match(/^\/u\/([^/]+)\/?$/i);
  if (pathMatch && pathMatch[1]) {
    try {
      return decodeURIComponent(pathMatch[1]);
    } catch (_) {
      return pathMatch[1];
    }
  }
  const params = new URLSearchParams(window.location.search);
  const q = params.get('user');
  return q ? q.trim() : '';
}

class TrophyVaultApp {
  constructor() {
    this.api = new TrophyVaultApi();
    this.games = [];
    this.stats = null;
    this.filteredGames = [];
    this.publicUsers = [];

    // Multi-user Auth & Viewing State
    this.setupRequired = false;
    this.registrationMode = 'closed';
    this.defaultUsername = '';
    this.authUser = null;
    this.viewedUsername = parseViewedUsernameFromLocation();

    // UI Filters & View State
    this.selectedPlatform = 'all';
    this.perfectOnly = false;
    this.searchQuery = '';
    this.currentSort = 'playtime_desc';
    this.currentView = 'grid';
    this.selectedModalGame = null;
    this.trophyFilter = 'all';
    this.avatarBlobReady = false;
    this.activeSettingsTab = 'about';

    // Share & Embed
    this.embedTheme = 'blue';
    this.embedFormat = 'passport';
    this.embedAppid = '';

    // Real-time Sync & SSE
    this.eventSource = null;
    this.autoRefreshInterval = null;
    this.syncPollTimer = null;
    this.steamSyncActive = false;
    this.recompLauncherSyncActive = false;
    this.cloudRedirectSyncActive = false;
    this.settingsCache = null;

    this.dom = {
      setupView: document.getElementById('setupView'),
      setupForm: document.getElementById('setupForm'),
      setupUsername: document.getElementById('setupUsername'),
      setupDisplayName: document.getElementById('setupDisplayName'),
      setupPassword: document.getElementById('setupPassword'),
      setupPasswordConfirm: document.getElementById('setupPasswordConfirm'),
      setupSubmitBtn: document.getElementById('setupSubmitBtn'),
      mainAppView: document.getElementById('mainAppView'),

      brandHomeBtn: document.getElementById('brandHomeBtn'),
      personaChip: document.getElementById('personaChip'),
      personaAvatarImg: document.getElementById('personaAvatarImg'),
      personaInitial: document.getElementById('personaInitial'),
      personaLabel: document.getElementById('personaLabel'),
      personaName: document.getElementById('personaName'),
      userSwitcherSelect: document.getElementById('userSwitcherSelect'),
      myVaultBtn: document.getElementById('myVaultBtn'),
      openAuthModalBtn: document.getElementById('openAuthModalBtn'),
      authBtnLabel: document.getElementById('authBtnLabel'),
      openSettingsModalBtn: document.getElementById('openSettingsModalBtn'),
      openShareModalBtn: document.getElementById('openShareModalBtn'),

      // Hero Stats & Links
      ovrScoreVal: document.getElementById('ovrScoreVal'),
      ovrTierVal: document.getElementById('ovrTierVal'),
      statTotalGames: document.getElementById('statTotalGames'),
      statCompletions: document.getElementById('statCompletions'),
      statCompletionRate: document.getElementById('statCompletionRate'),
      statCompletionFill: document.getElementById('statCompletionFill'),
      statPlaytime: document.getElementById('statPlaytime'),
      profileLinkSteam: document.getElementById('profileLinkSteam'),
      profileLinkRecomp: document.getElementById('profileLinkRecomp'),

      // Library
      libraryCountBadge: document.getElementById('libraryCountBadge'),
      searchInput: document.getElementById('searchInput'),
      searchClearBtn: document.getElementById('searchClearBtn'),
      platformFilters: document.getElementById('platformFilters'),
      filter100Btn: document.getElementById('filter100Btn'),
      sortSelect: document.getElementById('sortSelect'),
      viewGridBtn: document.getElementById('viewGridBtn'),
      viewTableBtn: document.getElementById('viewTableBtn'),
      gamesGrid: document.getElementById('gamesGrid'),
      gamesTableContainer: document.getElementById('gamesTableContainer'),
      gamesTableBody: document.getElementById('gamesTableBody'),
      emptyState: document.getElementById('emptyState'),
      emptyOpenSettingsBtn: document.getElementById('emptyOpenSettingsBtn'),
      appVersionBadge: document.getElementById('appVersionBadge'),

      // Auth Modal
      authModal: document.getElementById('authModal'),
      authModalCloseBtn: document.getElementById('authModalCloseBtn'),
      authModalTitle: document.getElementById('authModalTitle'),
      authTabLogin: document.getElementById('authTabLogin'),
      authTabRegister: document.getElementById('authTabRegister'),
      loginForm: document.getElementById('loginForm'),
      loginUsername: document.getElementById('loginUsername'),
      loginPassword: document.getElementById('loginPassword'),
      loginSubmitBtn: document.getElementById('loginSubmitBtn'),
      registerForm: document.getElementById('registerForm'),
      registerUsername: document.getElementById('registerUsername'),
      registerDisplayName: document.getElementById('registerDisplayName'),
      registerInviteGroup: document.getElementById('registerInviteGroup'),
      registerInviteCode: document.getElementById('registerInviteCode'),
      registerPassword: document.getElementById('registerPassword'),
      registerSubmitBtn: document.getElementById('registerSubmitBtn'),

      // Settings Tabs & Panels
      settingsModal: document.getElementById('settingsModal'),
      settingsModalCloseBtn: document.getElementById('settingsModalCloseBtn'),
      tabBtnProfile: document.getElementById('tabBtnProfile'),
      tabBtnSync: document.getElementById('tabBtnSync'),
      tabBtnAccount: document.getElementById('tabBtnAccount'),
      tabBtnAdmin: document.getElementById('tabBtnAdmin'),
      tabBtnAbout: document.getElementById('tabBtnAbout'),
      tabPanelProfile: document.getElementById('tabPanelProfile'),
      tabPanelSync: document.getElementById('tabPanelSync'),
      tabPanelAccount: document.getElementById('tabPanelAccount'),
      tabPanelAdmin: document.getElementById('tabPanelAdmin'),
      tabPanelAbout: document.getElementById('tabPanelAbout'),

      // Profile Settings
      saveProfileBtn: document.getElementById('saveProfileBtn'),
      settingsUsername: document.getElementById('settingsUsername'),
      settingsSlogan: document.getElementById('settingsSlogan'),
      settingsSteamProfileUrl: document.getElementById('settingsSteamProfileUrl'),
      settingsRecompLauncherUrl: document.getElementById('settingsRecompLauncherUrl'),
      avatarDropZone: document.getElementById('avatarDropZone'),
      avatarCanvas: document.getElementById('avatarCanvas'),
      avatarDropHint: document.getElementById('avatarDropHint'),
      avatarFileInput: document.getElementById('avatarFileInput'),
      avatarChooseFileBtn: document.getElementById('avatarChooseFileBtn'),
      avatarDeleteBtn: document.getElementById('avatarDeleteBtn'),
      avatarSaveBtn: document.getElementById('avatarSaveBtn'),

      // Sync Settings
      settingsRefreshBtn: document.getElementById('settingsRefreshBtn'),
      settingsSaveBtn: document.getElementById('settingsSaveBtn'),
      settingsForceSyncBtn: document.getElementById('settingsForceSyncBtn'),
      steamKeyStatusPill: document.getElementById('steamKeyStatusPill'),
      rlStatusPill: document.getElementById('rlStatusPill'),
      crStatusPill: document.getElementById('crStatusPill'),
      settingsSteamId: document.getElementById('settingsSteamId'),
      settingsCooldownSecs: document.getElementById('settingsCooldownSecs'),
      settingsSteamApiKey: document.getElementById('settingsSteamApiKey'),
      steamSyncMetaText: document.getElementById('steamSyncMetaText'),
      settingsRlUsername: document.getElementById('settingsRlUsername'),
      rlSyncMetaText: document.getElementById('rlSyncMetaText'),
      settingsForceSyncRlBtn: document.getElementById('settingsForceSyncRlBtn'),
      settingsCrEndpoint: document.getElementById('settingsCrEndpoint'),
      settingsCrBucket: document.getElementById('settingsCrBucket'),
      settingsCrAccountId: document.getElementById('settingsCrAccountId'),
      settingsCrAccessKey: document.getElementById('settingsCrAccessKey'),
      settingsCrSecretKey: document.getElementById('settingsCrSecretKey'),
      crSyncMetaText: document.getElementById('crSyncMetaText'),
      settingsForceSyncCrBtn: document.getElementById('settingsForceSyncCrBtn'),

      // Account Security
      accountIdentitySub: document.getElementById('accountIdentitySub'),
      logoutBtn: document.getElementById('logoutBtn'),
      accountCurrentPassword: document.getElementById('accountCurrentPassword'),
      accountNewPassword: document.getElementById('accountNewPassword'),
      changePasswordBtn: document.getElementById('changePasswordBtn'),
      apiKeyStatusPill: document.getElementById('apiKeyStatusPill'),
      revealedApiKeyBox: document.getElementById('revealedApiKeyBox'),
      revealedApiKeyInput: document.getElementById('revealedApiKeyInput'),
      copyRevealedApiKeyBtn: document.getElementById('copyRevealedApiKeyBtn'),
      rotateApiKeyBtn: document.getElementById('rotateApiKeyBtn'),
      revokeApiKeyBtn: document.getElementById('revokeApiKeyBtn'),
      purgeLibraryBtn: document.getElementById('purgeLibraryBtn'),

      // Server Admin
      adminRegModeSelect: document.getElementById('adminRegModeSelect'),
      adminDefaultUserSelect: document.getElementById('adminDefaultUserSelect'),
      adminAllowLanS3Checkbox: document.getElementById('adminAllowLanS3Checkbox'),
      adminSaveSettingsBtn: document.getElementById('adminSaveSettingsBtn'),
      adminNewUsername: document.getElementById('adminNewUsername'),
      adminNewPassword: document.getElementById('adminNewPassword'),
      adminNewRole: document.getElementById('adminNewRole'),
      adminCreateUserBtn: document.getElementById('adminCreateUserBtn'),
      adminUsersList: document.getElementById('adminUsersList'),
      adminCreateInviteBtn: document.getElementById('adminCreateInviteBtn'),
      revealedInviteBox: document.getElementById('revealedInviteBox'),
      revealedInviteInput: document.getElementById('revealedInviteInput'),
      copyRevealedInviteBtn: document.getElementById('copyRevealedInviteBtn'),
      adminInvitesList: document.getElementById('adminInvitesList'),

      // About
      aboutSignInNotice: document.getElementById('aboutSignInNotice'),
      aboutSignInBtn: document.getElementById('aboutSignInBtn'),

      // Game Detail Modal
      gameModal: document.getElementById('gameModal'),
      gameModalCloseBtn: document.getElementById('gameModalCloseBtn'),
      modalGameBanner: document.getElementById('modalGameBanner'),
      modalGamePlatform: document.getElementById('modalGamePlatform'),
      modalGameTitle: document.getElementById('modalGameTitle'),
      modalGameAppid: document.getElementById('modalGameAppid'),
      modalGamePlaytime: document.getElementById('modalGamePlaytime'),
      modalGameLastPlayedBullet: document.getElementById('modalGameLastPlayedBullet'),
      modalGameLastPlayed: document.getElementById('modalGameLastPlayed'),
      modalGamePct: document.getElementById('modalGamePct'),
      modalGameTrophies: document.getElementById('modalGameTrophies'),
      modalGameStatus: document.getElementById('modalGameStatus'),
      modalGameProgressFill: document.getElementById('modalGameProgressFill'),
      modalTrophyFilterPills: document.getElementById('modalTrophyFilterPills'),
      countAllTrophies: document.getElementById('countAllTrophies'),
      countUnlockedTrophies: document.getElementById('countUnlockedTrophies'),
      countLockedTrophies: document.getElementById('countLockedTrophies'),
      modalTrophiesList: document.getElementById('modalTrophiesList'),

      // Share Modal
      shareModal: document.getElementById('shareModal'),
      shareModalCloseBtn: document.getElementById('shareModalCloseBtn'),
      themeChips: document.getElementById('themeChips'),
      embedFormatSelect: document.getElementById('embedFormatSelect'),
      singleGameGroup: document.getElementById('singleGameGroup'),
      singleGameSelect: document.getElementById('singleGameSelect'),
      passportLiveImg: document.getElementById('passportLiveImg'),
      previewUrlDisplay: document.getElementById('previewUrlDisplay'),
      previewSpinner: document.getElementById('previewSpinner'),
      ghMarkdownSnippet: document.getElementById('ghMarkdownSnippet'),
      badgeMarkdownSnippet: document.getElementById('badgeMarkdownSnippet'),
      htmlTagSnippet: document.getElementById('htmlTagSnippet'),
      directUrlSnippet: document.getElementById('directUrlSnippet'),

      toastContainer: document.getElementById('toastContainer'),
      scrollToTopBtn: document.getElementById('scrollToTopBtn')
    };
  }

  activeTargetUsername() {
    return (this.viewedUsername || this.defaultUsername || '').trim();
  }

  isViewingDefaultUser() {
    const active = this.activeTargetUsername().toLowerCase();
    const def = (this.defaultUsername || '').trim().toLowerCase();
    return !active || (def && active === def);
  }

  async init() {
    this.loadSavedPreferences();
    this.bindEvents();
    await this.refreshAuthState();
    const health = await this.api.getHealth();
    if (this.dom.appVersionBadge && health?.version) {
      const rawVer = String(health.version).trim();
      this.dom.appVersionBadge.textContent = rawVer.startsWith('v') ? rawVer : `v${rawVer}`;
    }

    if (this.setupRequired) {
      this.renderViewMode();
      return;
    }

    this.renderViewMode();
    await this.refreshPublicUsers();
    this.initLiveEvents();
    this.initAutoRefresh();
    await this.loadData();
    this.updateShareEmbedConfig();
    this.refreshSettingsStatus();
    this.triggerBackgroundAutoSyncs();
  }

  async refreshAuthState() {
    const me = await this.api.getAuthMe();
    this.setupRequired = Boolean(me?.setup_required);
    this.registrationMode = me?.registration_mode || 'closed';
    this.defaultUsername = me?.default_username || '';
    this.authUser = me?.user || null;
    this.updateAuthHeaderUi();
  }

  renderViewMode() {
    if (this.setupRequired) {
      if (this.dom.setupView) this.dom.setupView.style.display = 'flex';
      if (this.dom.mainAppView) this.dom.mainAppView.style.display = 'none';
    } else {
      if (this.dom.setupView) this.dom.setupView.style.display = 'none';
      if (this.dom.mainAppView) this.dom.mainAppView.style.display = 'flex';
    }
  }

  updateAuthHeaderUi() {
    if (this.dom.authBtnLabel) {
      this.dom.authBtnLabel.textContent = this.authUser
        ? `@${this.authUser.username}`
        : 'Sign In';
    }
    if (this.dom.myVaultBtn) {
      const viewingDifferent =
        this.authUser &&
        this.viewedUsername &&
        this.viewedUsername.toLowerCase() !== this.authUser.username.toLowerCase();
      this.dom.myVaultBtn.style.display = viewingDifferent ? 'inline-flex' : 'none';
    }
    const canRegister = this.registrationMode === 'open' || this.registrationMode === 'invite';
    if (this.dom.authTabRegister) {
      this.dom.authTabRegister.style.display = canRegister ? 'inline-flex' : 'none';
    }
    if (this.dom.registerInviteGroup) {
      this.dom.registerInviteGroup.style.display = this.registrationMode === 'invite' ? 'flex' : 'none';
    }
  }

  async refreshPublicUsers() {
    this.publicUsers = await this.api.getPublicUsers();
    const sel = this.dom.userSwitcherSelect;
    if (!sel) return;

    if (this.publicUsers.length <= 1) {
      sel.style.display = 'none';
      return;
    }

    sel.innerHTML = '';
    const current = (this.viewedUsername || this.defaultUsername || '').toLowerCase();
    this.publicUsers.forEach(u => {
      const opt = document.createElement('option');
      opt.value = u.username;
      opt.textContent = `${u.display_name || u.username} (${u.total_games})`;
      if (u.username.toLowerCase() === current || (!current && u.is_default)) {
        opt.selected = true;
      }
      sel.appendChild(opt);
    });
    sel.style.display = 'inline-block';
  }

  async switchShowcaseUser(username, pushUrl = true) {
    const clean = (username || '').trim();
    this.viewedUsername = clean;
    if (pushUrl) {
      const nextUrl = clean && clean.toLowerCase() !== this.defaultUsername.toLowerCase()
        ? `/u/${encodeURIComponent(clean)}`
        : '/';
      window.history.pushState({ user: clean }, '', nextUrl);
    }
    this.updateAuthHeaderUi();
    this.initLiveEvents();
    await this.loadData();
    this.updateShareEmbedConfig();
    this.refreshSettingsStatus();
    this.triggerBackgroundAutoSyncs();
  }

  triggerBackgroundAutoSyncs() {
    const user = this.activeTargetUsername();
    this.api.syncSteam({ force: false, username: user }).catch(() => {});
    this.api.triggerRecompLauncherSync({ force: false, username: user }).catch(() => {});
    this.api.syncCloudRedirect({ force: false, username: user }).catch(() => {});
  }

  loadSavedPreferences() {
    try {
      const raw = localStorage.getItem(PREFS_STORAGE_KEY);
      if (!raw) return;
      const prefs = JSON.parse(raw);
      if (typeof prefs.selectedPlatform === 'string') {
        this.selectedPlatform = ['all', 'steam', 'recomp'].includes(prefs.selectedPlatform)
          ? prefs.selectedPlatform
          : 'all';
      }
      if (typeof prefs.perfectOnly === 'boolean') this.perfectOnly = prefs.perfectOnly;
      if (typeof prefs.currentSort === 'string') this.currentSort = prefs.currentSort;
      if (typeof prefs.currentView === 'string') this.currentView = prefs.currentView;

      this.dom.platformFilters?.querySelectorAll('.hud-filter-btn').forEach(btn => {
        if (btn.id === 'filter100Btn') return;
        btn.classList.toggle('active', (btn.dataset.platform || 'all') === this.selectedPlatform);
      });
      if (this.dom.filter100Btn) {
        this.dom.filter100Btn.classList.toggle('active', this.perfectOnly);
        this.dom.filter100Btn.dataset.perfect = String(this.perfectOnly);
        this.dom.filter100Btn.setAttribute('aria-pressed', String(this.perfectOnly));
      }
      if (this.dom.sortSelect) this.dom.sortSelect.value = this.currentSort;
      if (this.dom.viewGridBtn && this.dom.viewTableBtn) {
        this.dom.viewGridBtn.classList.toggle('active', this.currentView === 'grid');
        this.dom.viewGridBtn.setAttribute('aria-pressed', String(this.currentView === 'grid'));
        this.dom.viewTableBtn.classList.toggle('active', this.currentView === 'table');
        this.dom.viewTableBtn.setAttribute('aria-pressed', String(this.currentView === 'table'));
      }
    } catch (e) {
      console.warn('[TrophyVault] Error loading saved preferences:', e);
    }
  }

  savePreferences() {
    try {
      localStorage.setItem(
        PREFS_STORAGE_KEY,
        JSON.stringify({
          selectedPlatform: this.selectedPlatform,
          perfectOnly: this.perfectOnly,
          currentSort: this.currentSort,
          currentView: this.currentView
        })
      );
    } catch (_) {}
  }

  bindEvents() {
    // First-Time Setup Submit
    this.dom.setupForm?.addEventListener('submit', (e) => {
      e.preventDefault();
      this.submitFirstTimeSetup();
    });

    // Browser Back/Forward for /u/<username>
    window.addEventListener('popstate', () => {
      const next = parseViewedUsernameFromLocation();
      if (next !== this.viewedUsername) {
        this.switchShowcaseUser(next, false);
      }
    });

    // Brand Home button
    this.dom.brandHomeBtn?.addEventListener('click', () => {
      if (this.viewedUsername) this.switchShowcaseUser('');
    });
    this.dom.brandHomeBtn?.addEventListener('keydown', (e) => {
      if ((e.key === 'Enter' || e.key === ' ') && this.viewedUsername) {
        e.preventDefault();
        this.switchShowcaseUser('');
      }
    });

    // Switcher & My Vault
    this.dom.userSwitcherSelect?.addEventListener('change', (e) => {
      this.switchShowcaseUser(e.target.value);
    });
    this.dom.myVaultBtn?.addEventListener('click', () => {
      if (this.authUser) this.switchShowcaseUser(this.authUser.username);
    });

    // Auth button: opens Sign In modal if signed out, or Account settings tab if signed in
    this.dom.openAuthModalBtn?.addEventListener('click', () => {
      if (this.authUser) {
        this.openSettingsModal('account');
      } else {
        this.openAuthModal('login');
      }
    });
    this.dom.authModalCloseBtn?.addEventListener('click', () => this.closeModal(this.dom.authModal));
    this.dom.authTabLogin?.addEventListener('click', () => this.switchAuthTab('login'));
    this.dom.authTabRegister?.addEventListener('click', () => this.switchAuthTab('register'));
    this.dom.loginForm?.addEventListener('submit', (e) => {
      e.preventDefault();
      this.submitLogin();
    });
    this.dom.registerForm?.addEventListener('submit', (e) => {
      e.preventDefault();
      this.submitRegister();
    });

    // Empty State quick button
    this.dom.emptyOpenSettingsBtn?.addEventListener('click', () => this.openSettingsModal());

    // Settings Modal triggers & tabs
    this.dom.openSettingsModalBtn?.addEventListener('click', () => this.openSettingsModal());
    this.dom.settingsModalCloseBtn?.addEventListener('click', () => this.closeModal(this.dom.settingsModal));
    this.dom.tabBtnProfile?.addEventListener('click', () => this.switchSettingsTab('profile'));
    this.dom.tabBtnSync?.addEventListener('click', () => this.switchSettingsTab('sync'));
    this.dom.tabBtnAccount?.addEventListener('click', () => this.switchSettingsTab('account'));
    this.dom.tabBtnAdmin?.addEventListener('click', () => this.switchSettingsTab('admin'));
    this.dom.tabBtnAbout?.addEventListener('click', () => this.switchSettingsTab('about'));
    this.dom.aboutSignInBtn?.addEventListener('click', () => {
      this.closeModal(this.dom.settingsModal);
      this.openAuthModal('login');
    });

    // Profile & Integrations Save / Refresh / Sync
    this.dom.saveProfileBtn?.addEventListener('click', () => this.saveSettings({ section: 'profile' }));
    this.dom.settingsSaveBtn?.addEventListener('click', () => this.saveSettings({ section: 'sync' }));
    this.dom.settingsRefreshBtn?.addEventListener('click', async () => {
      await this.loadData();
      this.showToast('Library refreshed', 'Reloaded cached showcase data.');
    });
    this.dom.settingsForceSyncBtn?.addEventListener('click', () => this.forceSyncFromSettingsModal('steam'));
    this.dom.settingsForceSyncRlBtn?.addEventListener('click', () => this.forceSyncFromSettingsModal('recomplauncher'));
    this.dom.settingsForceSyncCrBtn?.addEventListener('click', () => this.forceSyncFromSettingsModal('cloudredirect'));

    // Account Security & Admin actions
    this.dom.logoutBtn?.addEventListener('click', () => this.submitLogout());
    this.dom.changePasswordBtn?.addEventListener('click', () => this.submitChangePassword());
    this.dom.rotateApiKeyBtn?.addEventListener('click', () => this.managePersonalApiKey('rotate'));
    this.dom.revokeApiKeyBtn?.addEventListener('click', () => this.managePersonalApiKey('revoke'));
    this.dom.copyRevealedApiKeyBtn?.addEventListener('click', () => {
      if (this.dom.revealedApiKeyInput?.value) {
        this.copyTextToClipboard(this.dom.revealedApiKeyInput.value, 'Copied API Key!');
      }
    });
    this.dom.purgeLibraryBtn?.addEventListener('click', () => this.submitPurgeLibrary());
    this.dom.adminSaveSettingsBtn?.addEventListener('click', () => this.submitAdminSaveSettings());
    this.dom.adminCreateUserBtn?.addEventListener('click', () => this.submitAdminCreateUser());
    this.dom.adminCreateInviteBtn?.addEventListener('click', () => this.submitAdminCreateInvite());
    this.dom.copyRevealedInviteBtn?.addEventListener('click', () => {
      if (this.dom.revealedInviteInput?.value) {
        this.copyTextToClipboard(this.dom.revealedInviteInput.value, 'Copied Invite Code!');
      }
    });

    // Search / Filter / Sort / View
    this.dom.searchInput?.addEventListener('input', (e) => {
      this.searchQuery = e.target.value.trim().toLowerCase();
      if (this.dom.searchClearBtn) {
        this.dom.searchClearBtn.style.display = this.searchQuery ? 'block' : 'none';
      }
      this.applyFilterAndSort();
    });
    this.dom.searchClearBtn?.addEventListener('click', () => {
      this.dom.searchInput.value = '';
      this.searchQuery = '';
      this.dom.searchClearBtn.style.display = 'none';
      this.applyFilterAndSort();
      this.dom.searchInput.focus();
    });
    this.dom.platformFilters?.addEventListener('click', (e) => {
      const btn = e.target.closest('.hud-filter-btn');
      if (!btn || btn.id === 'filter100Btn') return;
      this.dom.platformFilters.querySelectorAll('.hud-filter-btn').forEach(b => {
        if (b.id !== 'filter100Btn') b.classList.remove('active');
      });
      btn.classList.add('active');
      this.selectedPlatform = btn.dataset.platform || 'all';
      this.savePreferences();
      this.applyFilterAndSort();
    });
    this.dom.filter100Btn?.addEventListener('click', () => {
      this.perfectOnly = !this.perfectOnly;
      this.dom.filter100Btn.classList.toggle('active', this.perfectOnly);
      this.dom.filter100Btn.dataset.perfect = String(this.perfectOnly);
      this.dom.filter100Btn.setAttribute('aria-pressed', String(this.perfectOnly));
      this.savePreferences();
      this.applyFilterAndSort();
    });
    this.dom.sortSelect?.addEventListener('change', (e) => {
      this.currentSort = e.target.value;
      this.savePreferences();
      this.applyFilterAndSort();
    });
    this.dom.viewGridBtn?.addEventListener('click', () => this.setViewMode('grid'));
    this.dom.viewTableBtn?.addEventListener('click', () => this.setViewMode('table'));

    // Avatar Upload Controls inside Profile Tab
    this.dom.avatarChooseFileBtn?.addEventListener('click', () => this.dom.avatarFileInput?.click());
    this.dom.avatarDropZone?.addEventListener('click', () => this.dom.avatarFileInput?.click());
    this.dom.avatarFileInput?.addEventListener('change', (e) => {
      const file = e.target.files?.[0];
      if (file) this.handleAvatarFile(file);
    });
    this.dom.avatarDropZone?.addEventListener('dragover', (e) => {
      e.preventDefault();
      this.dom.avatarDropZone.classList.add('dragover');
    });
    this.dom.avatarDropZone?.addEventListener('dragleave', () => {
      this.dom.avatarDropZone.classList.remove('dragover');
    });
    this.dom.avatarDropZone?.addEventListener('drop', (e) => {
      e.preventDefault();
      this.dom.avatarDropZone.classList.remove('dragover');
      const file = e.dataTransfer?.files?.[0];
      if (file) this.handleAvatarFile(file);
    });
    this.dom.avatarSaveBtn?.addEventListener('click', () => this.saveAvatar());
    this.dom.avatarDeleteBtn?.addEventListener('click', () => this.deleteAvatar());

    // Game Modal
    this.dom.gameModalCloseBtn?.addEventListener('click', () => this.closeModal(this.dom.gameModal));
    this.dom.modalTrophyFilterPills?.addEventListener('click', (e) => {
      const pill = e.target.closest('.pill');
      if (!pill) return;
      this.dom.modalTrophyFilterPills.querySelectorAll('.pill').forEach(p => p.classList.remove('active'));
      pill.classList.add('active');
      this.trophyFilter = pill.dataset.filter || 'all';
      this.renderModalTrophies();
    });

    // Share Modal
    this.dom.openShareModalBtn?.addEventListener('click', () => {
      this.populateSingleGameDropdown();
      this.updateShareEmbedConfig();
      this.openModal(this.dom.shareModal);
    });
    this.dom.shareModalCloseBtn?.addEventListener('click', () => this.closeModal(this.dom.shareModal));
    this.dom.themeChips?.addEventListener('click', (e) => {
      const chip = e.target.closest('.hud-theme-chip');
      if (!chip) return;
      this.dom.themeChips.querySelectorAll('.hud-theme-chip').forEach(c => c.classList.remove('active'));
      chip.classList.add('active');
      this.embedTheme = chip.dataset.theme || 'blue';
      this.updateShareEmbedConfig();
    });
    this.dom.embedFormatSelect?.addEventListener('change', (e) => {
      this.embedFormat = e.target.value;
      if (this.dom.singleGameGroup) {
        this.dom.singleGameGroup.style.display = this.embedFormat === 'single' ? 'flex' : 'none';
      }
      this.updateShareEmbedConfig();
    });
    this.dom.singleGameSelect?.addEventListener('change', (e) => {
      this.embedAppid = e.target.value;
      this.updateShareEmbedConfig();
    });
    document.querySelectorAll('.hud-copy-btn').forEach(btn => {
      btn.addEventListener('click', () => {
        const targetId = btn.dataset.target;
        const map = {
          ghMarkdown: this.dom.ghMarkdownSnippet,
          badgeMarkdown: this.dom.badgeMarkdownSnippet,
          htmlTag: this.dom.htmlTagSnippet,
          directUrl: this.dom.directUrlSnippet
        };
        const inputEl = map[targetId];
        if (inputEl && inputEl.value) {
          this.copyTextToClipboard(inputEl.value, `Copied ${targetId} snippet!`);
        }
      });
    });

    // Backdrop & Escape modal closing
    [this.dom.gameModal, this.dom.shareModal, this.dom.settingsModal, this.dom.authModal].forEach(modal => {
      modal?.addEventListener('click', (e) => {
        if (e.target === modal) this.closeModal(modal);
      });
    });
    window.addEventListener('keydown', (e) => {
      if (e.key !== 'Escape') return;
      this.closeModal(this.dom.gameModal);
      this.closeModal(this.dom.shareModal);
      this.closeModal(this.dom.settingsModal);
      this.closeModal(this.dom.authModal);
    });

    // Scroll to top
    if (this.dom.scrollToTopBtn) {
      window.addEventListener('scroll', () => {
        this.dom.scrollToTopBtn.classList.toggle('is-visible', window.scrollY > 250);
      }, { passive: true });
      this.dom.scrollToTopBtn.addEventListener('click', () => {
        window.scrollTo({ top: 0, behavior: 'smooth' });
      });
    }
  }

  initLiveEvents() {
    if (typeof window === 'undefined' || typeof window.EventSource === 'undefined') return;
    if (this.eventSource) {
      try { this.eventSource.close(); } catch (_) {}
      this.eventSource = null;
    }
    try {
      const target = this.viewedUsername
        ? `/api/u/${encodeURIComponent(this.viewedUsername)}/events`
        : '/api/events';
      const source = new EventSource(target);
      this.eventSource = source;
      const onRefresh = () => {
        this.loadData({ silent: true });
        this.refreshSettingsStatus();
      };
      source.addEventListener('update', onRefresh);
      source.addEventListener('message', (e) => {
        if (e.data === 'refresh' || e.data === 'update') onRefresh();
      });
    } catch (_) {}
  }

  initAutoRefresh() {
    if (this.autoRefreshInterval) clearInterval(this.autoRefreshInterval);
    this.autoRefreshInterval = setInterval(() => {
      if (!this.setupRequired) this.loadData({ silent: true });
    }, 30000);
  }

  async loadData({ silent = false } = {}) {
    try {
      const targetUser = this.viewedUsername || '';
      const [stats, games] = await Promise.all([
        this.api.getStats(targetUser),
        this.api.getGames(targetUser)
      ]);
      this.games = Array.isArray(games)
        ? games.map(g => ({ ...g, name: cleanGameTitle(g.name) }))
        : [];
      this.stats = stats;
      this.renderHeaderAndHero();
      this.populateSingleGameDropdown();
      this.applyFilterAndSort();
    } catch (err) {
      console.error('[TrophyVault] Error loading data:', err);
      if (!silent) this.showToast('Failed to load library data');
    }
  }

  updatePersonaHeader(username, slogan) {
    const persona = (username || '').trim() || 'TrophyVault';
    if (this.dom.personaName) this.dom.personaName.textContent = persona;
    if (this.dom.personaInitial) this.dom.personaInitial.textContent = persona.charAt(0).toUpperCase();
    if (this.dom.personaLabel) {
      const cleanSlogan = (slogan || '').trim();
      this.dom.personaLabel.textContent = cleanSlogan ? cleanSlogan.toUpperCase() : '';
      this.dom.personaLabel.style.display = cleanSlogan ? 'block' : 'none';
    }
  }

  renderHeaderAndHero() {
    const games = this.games;
    const stats = this.stats || {};
    this.updatePersonaHeader(stats.username || stats.account_username, stats.slogan);

    const avatarPath = this.viewedUsername
      ? `/api/u/${encodeURIComponent(this.viewedUsername)}/avatar?t=${Date.now()}`
      : `/api/avatar?t=${Date.now()}`;
    if (this.dom.personaAvatarImg) {
      this.dom.personaAvatarImg.src = avatarPath;
      this.dom.personaAvatarImg.onload = () => {
        this.dom.personaAvatarImg.style.display = 'block';
        if (this.dom.personaInitial) this.dom.personaInitial.style.display = 'none';
      };
      this.dom.personaAvatarImg.onerror = () => {
        this.dom.personaAvatarImg.style.display = 'none';
        if (this.dom.personaInitial) this.dom.personaInitial.style.display = 'block';
      };
    }

    const totalGames = stats.total_games ?? games.length;
    const completedGames = stats.perfect_games ?? games.filter(g => g.platinum || g.pct === 100).length;
    const completionRate = stats.completion_rate !== undefined
      ? Number(stats.completion_rate)
      : (totalGames > 0 ? (completedGames / totalGames) * 100 : 0);
    const playtimeMinutes = stats.total_playtime_minutes !== undefined
      ? stats.total_playtime_minutes
      : games.reduce((acc, g) => acc + (g.playtime_minutes || 0), 0);
    let ovr = stats.ovr_score;
    if (ovr === undefined) ovr = 0;

    if (this.dom.ovrScoreVal) this.dom.ovrScoreVal.textContent = ovr;
    if (this.dom.ovrTierVal) this.dom.ovrTierVal.textContent = getOvrTier(ovr);
    if (this.dom.statTotalGames) this.dom.statTotalGames.textContent = totalGames;
    if (this.dom.statCompletions) this.dom.statCompletions.textContent = completedGames;
    if (this.dom.statCompletionRate) this.dom.statCompletionRate.textContent = `${completionRate.toFixed(1)}%`;
    if (this.dom.statCompletionFill) this.dom.statCompletionFill.style.width = `${Math.min(100, Math.max(0, completionRate))}%`;
    if (this.dom.statPlaytime) this.dom.statPlaytime.textContent = formatPlaytime(playtimeMinutes);

    const links = stats.links || {};
    const safeSteamUrl = sanitizeHttpUrl(links.steam_url);
    const safeRecompUrl = sanitizeHttpUrl(links.recomplauncher_url);
    if (this.dom.profileLinkSteam) {
      this.dom.profileLinkSteam.href = safeSteamUrl || '#';
      this.dom.profileLinkSteam.style.display = safeSteamUrl ? 'inline-flex' : 'none';
    }
    if (this.dom.profileLinkRecomp) {
      this.dom.profileLinkRecomp.href = safeRecompUrl || '#';
      this.dom.profileLinkRecomp.style.display = safeRecompUrl ? 'inline-flex' : 'none';
    }
  }

  applyFilterAndSort() {
    let result = [...this.games];
    if (this.selectedPlatform !== 'all') {
      result = result.filter(g => normalizePlatform(g.platform, g.source).toLowerCase() === this.selectedPlatform);
    }
    if (this.perfectOnly) {
      result = result.filter(g => g.platinum === true || g.pct === 100 || (g.unlocked === g.total && g.total > 0));
    }
    if (this.searchQuery) {
      result = result.filter(g =>
        (g.name || '').toLowerCase().includes(this.searchQuery) ||
        (g.appid || '').toString().toLowerCase().includes(this.searchQuery)
      );
    }
    result.sort((a, b) => {
      switch (this.currentSort) {
        case 'playtime_desc':
          return (b.playtime_minutes || 0) - (a.playtime_minutes || 0);
        case 'last_played_desc': {
          const lpDiff = (b.last_played || 0) - (a.last_played || 0);
          if (lpDiff !== 0) return lpDiff;
          const ptDiff = (b.playtime_minutes || 0) - (a.playtime_minutes || 0);
          if (ptDiff !== 0) return ptDiff;
          return (a.name || '').localeCompare(b.name || '');
        }
        case 'pct_desc':
          return (b.pct || 0) - (a.pct || 0);
        case 'pct_asc':
          return (a.pct || 0) - (b.pct || 0);
        case 'name_asc':
          return (a.name || '').localeCompare(b.name || '');
        case 'unlocked_desc':
          return (b.unlocked || 0) - (a.unlocked || 0);
        default:
          return 0;
      }
    });
    this.filteredGames = result;
    this.renderLibrary();
  }

  renderLibrary() {
    const count = this.filteredGames.length;
    if (this.dom.libraryCountBadge) {
      this.dom.libraryCountBadge.textContent = this.perfectOnly
        ? `${count} ${count === 1 ? 'PERFECT TITLE' : 'PERFECT TITLES'}`
        : `${count} ${count === 1 ? 'GAME' : 'GAMES'}`;
    }

    if (this.games.length === 0 || count === 0) {
      if (this.dom.gamesGrid) this.dom.gamesGrid.style.display = 'none';
      if (this.dom.gamesTableContainer) this.dom.gamesTableContainer.style.display = 'none';
      if (this.dom.emptyState) this.dom.emptyState.style.display = 'flex';
      return;
    }

    if (this.dom.emptyState) this.dom.emptyState.style.display = 'none';
    if (this.currentView === 'grid') {
      if (this.dom.gamesGrid) this.dom.gamesGrid.style.display = 'grid';
      if (this.dom.gamesTableContainer) this.dom.gamesTableContainer.style.display = 'none';
      this.renderGamesGrid();
    } else {
      if (this.dom.gamesGrid) this.dom.gamesGrid.style.display = 'none';
      if (this.dom.gamesTableContainer) this.dom.gamesTableContainer.style.display = 'block';
      this.renderGamesTable();
    }
  }

  getGameBannerUrl(game) {
    const coverUrl = game?.cover_url ? String(game.cover_url).trim() : '';
    if (coverUrl && (coverUrl.startsWith('https://') || coverUrl.startsWith('http://') || coverUrl.startsWith('/'))) {
      return coverUrl;
    }
    if (game?.appid && /^\d+$/.test(String(game.appid))) {
      return `https://shared.fastly.steamstatic.com/store_item_assets/steam/apps/${game.appid}/header.jpg`;
    }
    return generateFallbackBanner(game?.name, game?.platform);
  }

  renderGamesGrid() {
    if (!this.dom.gamesGrid) return;
    this.dom.gamesGrid.innerHTML = '';

    this.filteredGames.forEach(game => {
      const card = document.createElement('div');
      card.className = 'hud-game-card';
      card.setAttribute('role', 'button');
      card.setAttribute('tabindex', '0');

      const isCompleted = game.platinum === true || game.pct === 100 || (game.unlocked === game.total && game.total > 0);
      if (isCompleted) card.classList.add('is-perfect');

      const bannerUrl = this.getGameBannerUrl(game);
      const lastPlayedStr = game.last_played > 0 ? formatTrophyUnlockTime(game.last_played) : null;

      card.innerHTML = `
        <div class="hud-card-banner">
          <img class="hud-card-banner-img" src="${this.escapeHtml(bannerUrl)}" alt="${this.escapeHtml(game.name)}" loading="lazy">
          <div class="hud-card-banner-overlay"></div>
          <span class="hud-card-platform-tag">${this.escapeHtml(normalizePlatform(game.platform, game.source))}</span>
          ${isCompleted ? `
            <div class="hud-card-plat-badge" title="100% Completed">
              <svg viewBox="0 0 24 24" width="14" height="14" fill="currentColor">
                <path d="M12 2l3.09 6.26L22 9.27l-5 4.87 1.18 6.88L12 17.77l-6.18 3.25L7 14.14 2 9.27l6.91-1.01L12 2z"/>
              </svg>
            </div>
          ` : ''}
        </div>
        <div class="hud-card-content">
          <h3 class="hud-card-title" title="${this.escapeHtml(game.name)}">${this.escapeHtml(game.name)}</h3>
          <div class="hud-card-stats-row">
            <span class="hud-card-playtime">${formatPlaytime(game.playtime_minutes)}</span>
            <span class="hud-card-pct">${game.pct || 0}%</span>
          </div>
          <div class="hud-card-progress">
            <div class="hud-card-progress-fill ${isCompleted ? 'completed' : ''}" style="width: ${game.pct || 0}%;"></div>
          </div>
          <div class="hud-card-footer">
            <span>Trophies</span>
            <span><strong>${game.unlocked || 0}</strong> / ${game.total || 0}</span>
          </div>
          ${lastPlayedStr ? `
            <div class="hud-card-last-played">
              <span>Last Played</span>
              <span class="hud-card-last-played-date">${lastPlayedStr}</span>
            </div>
          ` : ''}
        </div>
      `;

      const img = card.querySelector('.hud-card-banner-img');
      img.addEventListener('error', () => {
        img.src = generateFallbackBanner(game.name, game.platform);
      });
      card.addEventListener('click', () => this.openGameModal(game));
      card.addEventListener('keydown', (e) => {
        if (e.key === 'Enter' || e.key === ' ') {
          e.preventDefault();
          this.openGameModal(game);
        }
      });
      this.dom.gamesGrid.appendChild(card);
    });
  }

  renderGamesTable() {
    if (!this.dom.gamesTableBody) return;
    this.dom.gamesTableBody.innerHTML = '';

    this.filteredGames.forEach(game => {
      const row = document.createElement('tr');
      const isCompleted = game.platinum === true || game.pct === 100 || (game.unlocked === game.total && game.total > 0);
      if (isCompleted) row.classList.add('is-perfect');
      const bannerUrl = this.getGameBannerUrl(game);
      let statusBadge = '<span class="table-status-pill status-in-progress">In Progress</span>';
      if (isCompleted) statusBadge = '<span class="table-status-pill status-completed">100% Complete</span>';
      else if (!game.unlocked) statusBadge = '<span class="table-status-pill status-not-started">Not Started</span>';
      const lastPlayedStr = game.last_played > 0 ? formatTrophyUnlockTime(game.last_played) : null;

      row.innerHTML = `
        <td class="col-game">
          <div class="table-game-wrap">
            <img class="table-game-thumb" src="${this.escapeHtml(bannerUrl)}" alt="${this.escapeHtml(game.name)}" loading="lazy">
            <span class="table-game-name">${this.escapeHtml(game.name)}</span>
          </div>
        </td>
        <td class="col-platform">${this.escapeHtml(normalizePlatform(game.platform, game.source))}</td>
        <td class="col-progress">
          <div style="display: flex; align-items: center; gap: 8px;">
            <div class="hud-card-progress" style="width: 80px;">
              <div class="hud-card-progress-fill ${isCompleted ? 'completed' : ''}" style="width: ${game.pct || 0}%;"></div>
            </div>
            <span style="font-family: var(--font-mono); font-size: 0.75rem;">${game.pct || 0}%</span>
          </div>
        </td>
        <td class="col-trophies" style="font-family: var(--font-mono);">${game.unlocked || 0} / ${game.total || 0}</td>
        <td class="col-playtime" style="font-family: var(--font-mono);">${formatPlaytime(game.playtime_minutes)}</td>
        <td class="col-last-played">${lastPlayedStr || '—'}</td>
        <td class="col-status">${statusBadge}</td>
        <td class="col-action"><button class="hud-btn hud-btn-outline" style="padding: 3px 8px; font-size: 0.72rem;">Inspect</button></td>
      `;

      const img = row.querySelector('.table-game-thumb');
      img.addEventListener('error', () => {
        img.src = generateFallbackBanner(game.name, game.platform);
      });
      row.addEventListener('click', () => this.openGameModal(game));
      this.dom.gamesTableBody.appendChild(row);
    });
  }

  setViewMode(mode) {
    this.currentView = mode;
    if (this.dom.viewGridBtn) {
      this.dom.viewGridBtn.classList.toggle('active', mode === 'grid');
      this.dom.viewGridBtn.setAttribute('aria-pressed', mode === 'grid');
    }
    if (this.dom.viewTableBtn) {
      this.dom.viewTableBtn.classList.toggle('active', mode === 'table');
      this.dom.viewTableBtn.setAttribute('aria-pressed', mode === 'table');
    }
    this.renderLibrary();
  }

  async openGameModal(gameOrId) {
    const game = typeof gameOrId === 'object' && gameOrId !== null
      ? gameOrId
      : this.games.find(g => String(g.id) === String(gameOrId) || String(g.appid) === String(gameOrId)) || null;
    if (!game) return;

    this.selectedModalGame = game;
    this.trophyFilter = 'all';
    this.dom.modalTrophyFilterPills?.querySelectorAll('.pill').forEach(p => {
      p.classList.toggle('active', p.dataset.filter === 'all');
    });

    const bannerUrl = this.getGameBannerUrl(game);
    if (this.dom.modalGameBanner) {
      const safeCssUrl = bannerUrl.replace(/['"()\\\r\n]/g, ch => encodeURIComponent(ch));
      this.dom.modalGameBanner.style.backgroundImage = `url('${safeCssUrl}')`;
    }
    if (this.dom.modalGamePlatform) {
      this.dom.modalGamePlatform.textContent = normalizePlatform(game.platform, game.source).toUpperCase();
    }
    if (this.dom.modalGameTitle) this.dom.modalGameTitle.textContent = game.name;
    if (this.dom.modalGameAppid) {
      if (game.appid) this.dom.modalGameAppid.textContent = `AppID: ${game.appid}`;
      else if (game.source === 'recomplauncher' && game.id) {
        this.dom.modalGameAppid.textContent = `RecompLauncher: ${String(game.id).replace(/^recomp:/, '')}`;
      } else this.dom.modalGameAppid.textContent = 'AppID: N/A';
    }
    if (this.dom.modalGamePlaytime) {
      this.dom.modalGamePlaytime.textContent = `Playtime: ${formatPlaytime(game.playtime_minutes)}`;
    }
    const lastPlayedStr = game.last_played > 0 ? formatTrophyUnlockTime(game.last_played) : null;
    if (this.dom.modalGameLastPlayed && this.dom.modalGameLastPlayedBullet) {
      this.dom.modalGameLastPlayed.textContent = lastPlayedStr ? `Last Played: ${lastPlayedStr}` : '';
      this.dom.modalGameLastPlayed.style.display = lastPlayedStr ? 'inline' : 'none';
      this.dom.modalGameLastPlayedBullet.style.display = lastPlayedStr ? 'inline' : 'none';
    }

    const updateProgressStats = () => {
      const isPerfect = game.platinum === true || game.pct === 100;
      if (this.dom.modalGamePct) this.dom.modalGamePct.textContent = `${game.pct || 0}%`;
      if (this.dom.modalGameTrophies) this.dom.modalGameTrophies.textContent = `${game.unlocked || 0} / ${game.total || 0}`;
      if (this.dom.modalGameProgressFill) this.dom.modalGameProgressFill.style.width = `${game.pct || 0}%`;
      if (this.dom.modalGameStatus) {
        this.dom.modalGameStatus.textContent = isPerfect ? '100% Perfect' : (game.unlocked > 0 ? 'In Progress' : 'Not Started');
        this.dom.modalGameStatus.style.color = isPerfect ? 'var(--gold)' : 'var(--cyan)';
      }
    };
    updateProgressStats();
    this.openModal(this.dom.gameModal);

    const lookupId = game.id || game.appid;
    if (lookupId) {
      try {
        const trophies = await this.api.getGameTrophies(lookupId, this.viewedUsername);
        if (Array.isArray(trophies)) {
          game.trophies = trophies;
          if (trophies.length > 0) {
            const unlockedCount = trophies.filter(t => Boolean(t.unlocked_time || t.unlocked)).length;
            game.total = trophies.length;
            game.unlocked = unlockedCount;
            game.pct = Math.round((unlockedCount / trophies.length) * 100);
            updateProgressStats();
          }
        }
      } catch (err) {
        console.warn('[TrophyVault] Error loading trophies:', err);
      }
    }

    if (this.selectedModalGame === game) this.renderModalTrophies();
  }

  renderModalTrophies() {
    if (!this.dom.modalTrophiesList || !this.selectedModalGame) return;
    const trophies = this.selectedModalGame.trophies || [];
    const unlockedCount = trophies.filter(t => Boolean(t.unlocked_time || t.unlocked)).length;
    const lockedCount = trophies.length - unlockedCount;

    if (this.dom.countAllTrophies) this.dom.countAllTrophies.textContent = trophies.length;
    if (this.dom.countUnlockedTrophies) this.dom.countUnlockedTrophies.textContent = unlockedCount;
    if (this.dom.countLockedTrophies) this.dom.countLockedTrophies.textContent = lockedCount;

    const filtered = trophies.filter(t => {
      const isU = Boolean(t.unlocked_time || t.unlocked);
      if (this.trophyFilter === 'unlocked') return isU;
      if (this.trophyFilter === 'locked') return !isU;
      return true;
    });

    if (filtered.length === 0) {
      this.dom.modalTrophiesList.innerHTML = `
        <div class="hud-trophies-empty">
          <div class="empty-icon">&#127942;</div>
          <p class="empty-title">No Trophies Defined</p>
          <p class="empty-desc">No trophy entries match this filter for the selected game.</p>
        </div>
      `;
      return;
    }

    this.dom.modalTrophiesList.innerHTML = '';
    filtered.forEach(t => {
      const isU = Boolean(t.unlocked_time || t.unlocked);
      const unlockDate = isU ? formatTrophyUnlockTime(t.unlocked_time) : null;
      const item = document.createElement('div');
      item.className = `hud-trophy-card hud-trophy-item ${isU ? 'unlocked' : 'locked'}`;
      item.innerHTML = `
        <div class="trophy-info">
          <div class="trophy-top-line">
            <span class="trophy-name">${this.escapeHtml(t.name || t.id)}</span>
            <span class="trophy-status-badge ${isU ? 'status-unlocked' : 'status-locked'}">
              <span>${isU ? (unlockDate ? `Unlocked (${unlockDate})` : 'Unlocked') : 'Locked'}</span>
            </span>
          </div>
          <div class="trophy-desc">${this.escapeHtml(t.description || 'Hidden achievement')}</div>
        </div>
      `;
      this.dom.modalTrophiesList.appendChild(item);
    });
  }

  populateSingleGameDropdown() {
    const sel = this.dom.singleGameSelect;
    if (!sel) return;
    const prev = sel.value || this.embedAppid;
    sel.innerHTML = '';
    const sorted = [...this.games].sort((a, b) => (b.pct - a.pct) || (b.playtime_minutes - a.playtime_minutes));
    sorted.forEach(g => {
      const opt = document.createElement('option');
      const val = g.appid || g.id;
      opt.value = val;
      opt.textContent = `${g.name} (${g.pct || 0}%)`;
      if (String(val) === String(prev)) opt.selected = true;
      sel.appendChild(opt);
    });
    if (!sel.value && sorted.length > 0) sel.selectedIndex = 0;
  }

  updateShareEmbedConfig() {
    const origin = window.location.origin || 'http://localhost:5050';
    const userTarget = this.activeTargetUsername();
    const useScoped = Boolean(userTarget && !this.isViewingDefaultUser());
    const apiBase = useScoped ? `/api/u/${encodeURIComponent(userTarget)}` : '/api';
    const linkUrl = useScoped ? `${origin}/u/${encodeURIComponent(userTarget)}` : `${origin}/`;

    let path = '';
    if (this.embedFormat === 'badge') {
      path = `${apiBase}/badge.svg?theme=${this.embedTheme}`;
    } else if (this.embedFormat === 'single') {
      const appid = this.dom.singleGameSelect?.value || this.embedAppid || '';
      path = `${apiBase}/passport.svg?theme=${this.embedTheme}&mode=single&appid=${encodeURIComponent(appid)}`;
    } else {
      path = `${apiBase}/passport.svg?theme=${this.embedTheme}&mode=passport`;
    }

    const fullUrl = `${origin}${path}`;
    if (this.dom.previewUrlDisplay) this.dom.previewUrlDisplay.textContent = path;
    if (this.dom.passportLiveImg) {
      if (this.dom.previewSpinner) this.dom.previewSpinner.style.display = 'flex';
      this.dom.passportLiveImg.style.opacity = '0.3';
      const tempImg = new Image();
      tempImg.onload = tempImg.onerror = () => {
        this.dom.passportLiveImg.src = fullUrl;
        this.dom.passportLiveImg.style.opacity = '1';
        if (this.dom.previewSpinner) this.dom.previewSpinner.style.display = 'none';
      };
      tempImg.src = fullUrl;
    }

    const badgeUrl = `${origin}${apiBase}/badge.svg?theme=${this.embedTheme}`;
    if (this.dom.ghMarkdownSnippet) this.dom.ghMarkdownSnippet.value = `[![TrophyVault](${fullUrl})](${linkUrl})`;
    if (this.dom.badgeMarkdownSnippet) this.dom.badgeMarkdownSnippet.value = `[![TrophyVault Badge](${badgeUrl})](${linkUrl})`;
    if (this.dom.htmlTagSnippet) this.dom.htmlTagSnippet.value = `<img src="${fullUrl}" alt="TrophyVault Passport" />`;
    if (this.dom.directUrlSnippet) this.dom.directUrlSnippet.value = fullUrl;
  }

  // ===========================================================================
  // First-Time Setup, Login, Register, Settings Tabs & Admin Controls
  // ===========================================================================

  async submitFirstTimeSetup() {
    const username = this.dom.setupUsername?.value.trim() || '';
    const display_name = this.dom.setupDisplayName?.value.trim() || '';
    const password = this.dom.setupPassword?.value || '';
    const confirm = this.dom.setupPasswordConfirm?.value || '';

    if (password !== confirm) {
      this.showToast('Passwords do not match', 'Please confirm the same password.');
      return;
    }

    const btn = this.dom.setupSubmitBtn;
    if (btn) { btn.disabled = true; btn.textContent = 'Creating Admin...'; }

    try {
      await this.api.setupAdmin({ username, password, display_name: display_name || undefined });
      this.viewedUsername = '';
      await this.refreshAuthState();
      this.renderViewMode();
      await this.refreshPublicUsers();
      this.initLiveEvents();
      this.initAutoRefresh();
      await this.loadData();
      this.updateShareEmbedConfig();
      this.refreshSettingsStatus();
      this.showToast('Admin account created!', `Welcome, ${username}`);
    } catch (err) {
      this.showToast('Setup failed', err.message);
    } finally {
      if (btn) { btn.disabled = false; btn.textContent = 'Create Admin Account & Initialize Vault'; }
    }
  }

  openAuthModal(tab = 'login') {
    this.updateAuthHeaderUi();
    this.switchAuthTab(tab);
    this.openModal(this.dom.authModal);
    if (tab === 'login') this.dom.loginUsername?.focus();
  }

  switchAuthTab(tab) {
    const isReg = tab === 'register' && (this.registrationMode === 'open' || this.registrationMode === 'invite');
    if (this.dom.authTabLogin) this.dom.authTabLogin.classList.toggle('active', !isReg);
    if (this.dom.authTabRegister) this.dom.authTabRegister.classList.toggle('active', isReg);
    if (this.dom.loginForm) this.dom.loginForm.style.display = isReg ? 'none' : 'flex';
    if (this.dom.registerForm) this.dom.registerForm.style.display = isReg ? 'flex' : 'none';
    if (this.dom.authModalTitle) {
      this.dom.authModalTitle.textContent = isReg ? 'Create TrophyVault Account' : 'Sign In to TrophyVault';
    }
  }

  async submitLogin() {
    const username = this.dom.loginUsername?.value.trim() || '';
    const password = this.dom.loginPassword?.value || '';
    const btn = this.dom.loginSubmitBtn;
    if (btn) { btn.disabled = true; btn.textContent = 'Signing in...'; }
    try {
      await this.api.login({ username, password });
      if (this.dom.loginPassword) this.dom.loginPassword.value = '';
      await this.refreshAuthState();
      this.closeModal(this.dom.authModal);
      this.showToast('Signed in', `Welcome back, ${this.authUser?.display_name || username}`);
      if (this.authUser) {
        await this.switchShowcaseUser(this.authUser.username);
      }
    } catch (err) {
      this.showToast('Sign in failed', err.message);
    } finally {
      if (btn) { btn.disabled = false; btn.textContent = 'Sign In'; }
    }
  }

  async submitRegister() {
    const username = this.dom.registerUsername?.value.trim() || '';
    const display_name = this.dom.registerDisplayName?.value.trim() || '';
    const invite_code = this.dom.registerInviteCode?.value.trim() || '';
    const password = this.dom.registerPassword?.value || '';
    const btn = this.dom.registerSubmitBtn;
    if (btn) { btn.disabled = true; btn.textContent = 'Creating account...'; }
    try {
      await this.api.register({
        username,
        password,
        display_name: display_name || undefined,
        invite_code: invite_code || undefined
      });
      if (this.dom.registerPassword) this.dom.registerPassword.value = '';
      await this.refreshAuthState();
      await this.refreshPublicUsers();
      this.closeModal(this.dom.authModal);
      this.showToast('Account created!', `Signed in as ${username}`);
      await this.switchShowcaseUser(username);
    } catch (err) {
      this.showToast('Registration failed', err.message);
    } finally {
      if (btn) { btn.disabled = false; btn.textContent = 'Create Account'; }
    }
  }

  async submitLogout() {
    try {
      await this.api.logout();
      await this.refreshAuthState();
      this.closeModal(this.dom.settingsModal);
      this.showToast('Signed out');
      this.refreshSettingsStatus();
    } catch (err) {
      this.showToast('Logout failed', err.message);
    }
  }

  switchSettingsTab(tab) {
    const signedIn = Boolean(this.authUser);
    const isAdmin = this.authUser?.role === 'admin';
    let target = tab;
    if (!signedIn && (target === 'profile' || target === 'sync' || target === 'account' || target === 'admin')) {
      target = 'about';
    }
    if (!isAdmin && target === 'admin') {
      target = signedIn ? 'profile' : 'about';
    }
    this.activeSettingsTab = target;

    const tabs = [
      ['profile', this.dom.tabBtnProfile, this.dom.tabPanelProfile, signedIn],
      ['sync', this.dom.tabBtnSync, this.dom.tabPanelSync, signedIn],
      ['account', this.dom.tabBtnAccount, this.dom.tabPanelAccount, signedIn],
      ['admin', this.dom.tabBtnAdmin, this.dom.tabPanelAdmin, isAdmin],
      ['about', this.dom.tabBtnAbout, this.dom.tabPanelAbout, true]
    ];

    tabs.forEach(([name, btn, panel, visible]) => {
      if (btn) {
        btn.style.display = visible ? 'inline-flex' : 'none';
        btn.classList.toggle('active', name === target);
      }
      if (panel) {
        panel.style.display = visible && name === target ? 'flex' : 'none';
      }
    });

    if (target === 'admin' && isAdmin) {
      this.loadAdminData();
    }
  }

  async refreshSettingsStatus() {
    const target = this.authUser ? this.authUser.username : this.viewedUsername;
    const settings = await this.api.getSettings(target);
    if (!settings) return null;
    this.settingsCache = settings;

    if (settings.steam?.sync_in_progress || settings.recomplauncher?.sync_in_progress || settings.cloudredirect?.sync_in_progress) {
      this.startSyncPolling();
    }
    return settings;
  }

  startSyncPolling() {
    if (this.syncPollTimer) return;
    let ticks = 0;
    this.syncPollTimer = setInterval(async () => {
      ticks += 1;
      const settings = await this.refreshSettingsStatus();
      if (!settings) return;
      const busy = settings.steam?.sync_in_progress || settings.recomplauncher?.sync_in_progress || settings.cloudredirect?.sync_in_progress;
      if (!busy || ticks >= 60) {
        clearInterval(this.syncPollTimer);
        this.syncPollTimer = null;
        await this.loadData({ silent: true });
      }
    }, 3000);
  }

  async openSettingsModal(requestedTab = null) {
    await this.refreshAuthState();
    const defaultTab = requestedTab || (this.authUser ? 'profile' : 'about');
    this.switchSettingsTab(defaultTab);

    if (this.dom.aboutSignInNotice) {
      this.dom.aboutSignInNotice.style.display = this.authUser ? 'none' : 'block';
    }

    if (this.authUser) {
      this.resetAvatarPreviewInSettings();
      const settings = (await this.api.getSettings(this.authUser.username)) || this.settingsCache;
      this.settingsCache = settings;

      if (this.dom.accountIdentitySub) {
        this.dom.accountIdentitySub.textContent = `Signed in as @${this.authUser.username} (${this.authUser.role.toUpperCase()})`;
      }
      if (this.dom.apiKeyStatusPill) {
        this.dom.apiKeyStatusPill.textContent = this.authUser.has_api_key ? 'ACTIVE' : 'NOT SET';
        this.dom.apiKeyStatusPill.className = `hud-status-pill ${this.authUser.has_api_key ? 'pill-ok' : 'pill-muted'}`;
      }
      if (this.dom.revealedApiKeyBox) this.dom.revealedApiKeyBox.style.display = 'none';

      if (settings) {
        const p = settings.profile || {};
        const steam = settings.steam || {};
        const rl = settings.recomplauncher || {};
        const cr = settings.cloudredirect || {};

        if (this.dom.settingsUsername) this.dom.settingsUsername.value = p.username ?? this.authUser.display_name;
        if (this.dom.settingsSlogan) this.dom.settingsSlogan.value = p.slogan ?? '';
        if (this.dom.settingsSteamProfileUrl) this.dom.settingsSteamProfileUrl.value = p.steam_profile_url || '';
        if (this.dom.settingsRecompLauncherUrl) this.dom.settingsRecompLauncherUrl.value = p.recomplauncher_profile_url || '';

        if (this.dom.settingsSteamId) this.dom.settingsSteamId.value = steam.steam_id || '';
        if (this.dom.settingsCooldownSecs) this.dom.settingsCooldownSecs.value = steam.cooldown_secs ?? 300;
        if (this.dom.settingsSteamApiKey) {
          this.dom.settingsSteamApiKey.value = '';
          this.dom.settingsSteamApiKey.placeholder = steam.api_key_configured
            ? 'Configured (leave blank to keep)'
            : 'Enter Steam Web API key';
        }
        if (this.dom.steamKeyStatusPill) {
          this.dom.steamKeyStatusPill.textContent = steam.api_key_configured ? 'CONFIGURED' : 'NOT CONFIGURED';
          this.dom.steamKeyStatusPill.className = `hud-status-pill ${steam.api_key_configured ? 'pill-ok' : 'pill-warn'}`;
        }
        if (this.dom.steamSyncMetaText) {
          const at = steam.last_sync_at ? formatTrophyUnlockTime(steam.last_sync_at) : 'Never';
          this.dom.steamSyncMetaText.textContent = `Last sync: ${at}${steam.last_sync_message ? ` • ${steam.last_sync_message}` : ''}`;
        }

        if (this.dom.settingsRlUsername) this.dom.settingsRlUsername.value = rl.username || '';
        if (this.dom.rlStatusPill) {
          this.dom.rlStatusPill.textContent = rl.configured ? 'CONFIGURED' : 'NOT CONFIGURED';
          this.dom.rlStatusPill.className = `hud-status-pill ${rl.configured ? 'pill-ok' : 'pill-warn'}`;
        }
        if (this.dom.rlSyncMetaText) {
          const at = rl.last_sync_at ? formatTrophyUnlockTime(rl.last_sync_at) : 'Never';
          this.dom.rlSyncMetaText.textContent = `Last sync: ${at}${rl.last_sync_message ? ` • ${rl.last_sync_message}` : ''}`;
        }

        if (this.dom.settingsCrEndpoint) {
          this.dom.settingsCrEndpoint.value = cr.endpoint || '';
          this.dom.settingsCrEndpoint.placeholder = settings.allow_lan_s3
            ? 'https://s3.example.com or http://192.168.0.100:9000'
            : 'https://s3.example.com (LAN IPs restricted to Admin)';
        }
        if (this.dom.settingsCrBucket) this.dom.settingsCrBucket.value = cr.bucket || '';
        if (this.dom.settingsCrAccountId) this.dom.settingsCrAccountId.value = cr.account_id || '';
        if (this.dom.settingsCrAccessKey) {
          this.dom.settingsCrAccessKey.value = '';
          this.dom.settingsCrAccessKey.placeholder = cr.access_key_configured ? 'Configured (leave blank to keep)' : 'Enter S3 access key';
        }
        if (this.dom.settingsCrSecretKey) {
          this.dom.settingsCrSecretKey.value = '';
          this.dom.settingsCrSecretKey.placeholder = cr.secret_key_configured ? 'Configured (leave blank to keep)' : 'Enter S3 secret key';
        }
        if (this.dom.crStatusPill) {
          this.dom.crStatusPill.textContent = cr.configured ? 'CONFIGURED' : 'NOT CONFIGURED';
          this.dom.crStatusPill.className = `hud-status-pill ${cr.configured ? 'pill-ok' : 'pill-warn'}`;
        }
        if (this.dom.crSyncMetaText) {
          const at = cr.last_sync_at ? formatTrophyUnlockTime(cr.last_sync_at) : 'Never';
          this.dom.crSyncMetaText.textContent = `Last sync: ${at}${cr.last_sync_message ? ` • ${cr.last_sync_message}` : ''}`;
        }
      }
    }

    this.openModal(this.dom.settingsModal);
  }

  async saveSettings({ section = 'all' } = {}) {
    if (!this.authUser) {
      this.showToast('Sign in required', 'Please sign in to save settings.');
      return;
    }

    const payload = {
      username: this.dom.settingsUsername?.value.trim() ?? '',
      slogan: this.dom.settingsSlogan?.value.trim() ?? '',
      steam_profile_url: this.dom.settingsSteamProfileUrl?.value.trim() ?? '',
      recomplauncher_profile_url: this.dom.settingsRecompLauncherUrl?.value.trim() ?? '',
      steam_id: this.dom.settingsSteamId?.value.trim() ?? '',
      steam_sync_cooldown_secs: Number(this.dom.settingsCooldownSecs?.value ?? 300),
      recomplauncher_username: this.dom.settingsRlUsername?.value.trim() ?? '',
      cloudredirect_s3_endpoint: this.dom.settingsCrEndpoint?.value.trim() ?? '',
      cloudredirect_s3_bucket: this.dom.settingsCrBucket?.value.trim() ?? '',
      cloudredirect_account_id: this.dom.settingsCrAccountId?.value.trim() ?? ''
    };
    const steamKey = this.dom.settingsSteamApiKey?.value.trim();
    if (steamKey) payload.steam_api_key = steamKey;
    const crAk = this.dom.settingsCrAccessKey?.value.trim();
    if (crAk) payload.cloudredirect_s3_access_key = crAk;
    const crSk = this.dom.settingsCrSecretKey?.value.trim();
    if (crSk) payload.cloudredirect_s3_secret_key = crSk;

    const btn = section === 'profile' ? this.dom.saveProfileBtn : this.dom.settingsSaveBtn;
    const prevLabel = btn?.textContent || 'Save';
    if (btn) { btn.disabled = true; btn.textContent = 'Saving...'; }

    try {
      if (this.avatarBlobReady && this.dom.avatarCanvas) {
        const blob = await this.canvasToPngBlob(this.dom.avatarCanvas);
        await this.api.uploadAvatar(blob);
        this.avatarBlobReady = false;
      }
      const updated = await this.api.updateSettings(payload);
      this.settingsCache = updated;
      await this.refreshPublicUsers();
      await this.loadData({ silent: true });
      this.updateShareEmbedConfig();
      this.showToast('Settings saved', 'Updated your vault configuration.');
      this.closeModal(this.dom.settingsModal);
    } catch (err) {
      this.showToast('Save failed', err.message);
    } finally {
      if (btn) { btn.disabled = false; btn.textContent = prevLabel; }
    }
  }

  async forceSyncFromSettingsModal(provider) {
    if (!this.authUser) {
      this.showToast('Sign in required');
      return;
    }
    try {
      let res;
      if (provider === 'steam') {
        res = await this.api.syncSteam({ force: true, username: this.authUser.username });
      } else if (provider === 'recomplauncher') {
        res = await this.api.triggerRecompLauncherSync({ force: true, username: this.authUser.username });
      } else {
        res = await this.api.syncCloudRedirect({ force: true, username: this.authUser.username });
      }
      if (res?.status === 'not_configured') {
        this.showToast('Integration not configured', res.message || 'Check your settings above.');
        return;
      }
      this.startSyncPolling();
      this.showToast('Sync started', `Running ${provider} sync in background...`);
      this.closeModal(this.dom.settingsModal);
    } catch (err) {
      this.showToast('Sync failed', err.message);
    }
  }

  async submitChangePassword() {
    const current_password = this.dom.accountCurrentPassword?.value || '';
    const new_password = this.dom.accountNewPassword?.value || '';
    try {
      await this.api.changePassword({ current_password, new_password });
      if (this.dom.accountCurrentPassword) this.dom.accountCurrentPassword.value = '';
      if (this.dom.accountNewPassword) this.dom.accountNewPassword.value = '';
      this.showToast('Password updated');
    } catch (err) {
      this.showToast('Password update failed', err.message);
    }
  }

  async managePersonalApiKey(action) {
    try {
      const res = await this.api.manageApiKey(action);
      if (this.authUser) this.authUser.has_api_key = Boolean(res.has_api_key);
      if (this.dom.apiKeyStatusPill) {
        this.dom.apiKeyStatusPill.textContent = res.has_api_key ? 'ACTIVE' : 'NOT SET';
        this.dom.apiKeyStatusPill.className = `hud-status-pill ${res.has_api_key ? 'pill-ok' : 'pill-muted'}`;
      }
      if (res.api_key && this.dom.revealedApiKeyBox && this.dom.revealedApiKeyInput) {
        this.dom.revealedApiKeyInput.value = res.api_key;
        this.dom.revealedApiKeyBox.style.display = 'flex';
        this.showToast('API Key generated', 'Copy it now — it will not be shown again.');
      } else {
        if (this.dom.revealedApiKeyBox) this.dom.revealedApiKeyBox.style.display = 'none';
        this.showToast('API Key revoked');
      }
    } catch (err) {
      this.showToast('API key operation failed', err.message);
    }
  }

  async submitPurgeLibrary() {
    if (!window.confirm('Purge all games and trophies from your vault? Your account and settings will be preserved.')) {
      return;
    }
    try {
      await this.api.purgeLibrary();
      await this.loadData();
      this.showToast('Library purged');
    } catch (err) {
      this.showToast('Purge failed', err.message);
    }
  }

  async loadAdminData() {
    try {
      const [settings, users, invites] = await Promise.all([
        this.api.getAdminSettings(),
        this.api.listAdminUsers(),
        this.api.listInvites()
      ]);

      if (this.dom.adminRegModeSelect && settings?.registration_mode) {
        this.dom.adminRegModeSelect.value = settings.registration_mode;
      }
      if (this.dom.adminAllowLanS3Checkbox) {
        this.dom.adminAllowLanS3Checkbox.checked = Boolean(settings?.allow_user_lan_s3);
      }

      if (this.dom.adminDefaultUserSelect && Array.isArray(users)) {
        this.dom.adminDefaultUserSelect.innerHTML = '';
        users.filter(u => !u.disabled).forEach(u => {
          const opt = document.createElement('option');
          opt.value = u.username;
          opt.textContent = `${u.username} (${u.role})`;
          if (u.username.toLowerCase() === (settings?.default_username || '').toLowerCase()) {
            opt.selected = true;
          }
          this.dom.adminDefaultUserSelect.appendChild(opt);
        });
      }

      this.renderAdminUsers(Array.isArray(users) ? users : []);
      this.renderAdminInvites(Array.isArray(invites) ? invites : []);
    } catch (err) {
      this.showToast('Failed loading admin panel', err.message);
    }
  }

  renderAdminUsers(users) {
    const container = this.dom.adminUsersList;
    if (!container) return;
    container.innerHTML = '';

    users.forEach(u => {
      const row = document.createElement('div');
      row.className = 'hud-admin-row';
      const isSelf = this.authUser && u.id === this.authUser.id;
      row.innerHTML = `
        <div class="hud-admin-row-info">
          <div class="hud-admin-row-title">
            <span>${this.escapeHtml(u.username)}</span>
            <span class="hud-status-pill ${u.role === 'admin' ? 'pill-ok' : 'pill-muted'}">${this.escapeHtml(u.role.toUpperCase())}</span>
            ${u.disabled ? '<span class="hud-status-pill pill-warn">DISABLED</span>' : ''}
          </div>
          <div class="hud-admin-row-sub">${this.escapeHtml(u.display_name)} &bull; ${u.total_games} games</div>
        </div>
        <div class="hud-admin-row-actions">
          <button type="button" class="hud-btn hud-btn-outline hud-btn-sm admin-view-btn">View</button>
          ${!isSelf ? `
            <button type="button" class="hud-btn hud-btn-outline hud-btn-sm admin-role-btn">${u.role === 'admin' ? 'Demote' : 'Make Admin'}</button>
            <button type="button" class="hud-btn hud-btn-outline hud-btn-sm admin-disable-btn">${u.disabled ? 'Enable' : 'Disable'}</button>
            <button type="button" class="hud-btn hud-btn-danger hud-btn-sm admin-del-btn">Delete</button>
          ` : '<span class="hud-status-pill pill-muted">YOU</span>'}
        </div>
      `;

      row.querySelector('.admin-view-btn')?.addEventListener('click', () => {
        this.closeModal(this.dom.settingsModal);
        this.switchShowcaseUser(u.username);
      });
      row.querySelector('.admin-role-btn')?.addEventListener('click', async () => {
        try {
          await this.api.updateAdminUser(u.id, { role: u.role === 'admin' ? 'user' : 'admin' });
          this.loadAdminData();
        } catch (e) { this.showToast('Update failed', e.message); }
      });
      row.querySelector('.admin-disable-btn')?.addEventListener('click', async () => {
        try {
          await this.api.updateAdminUser(u.id, { disabled: !u.disabled });
          this.loadAdminData();
          this.refreshPublicUsers();
        } catch (e) { this.showToast('Update failed', e.message); }
      });
      row.querySelector('.admin-del-btn')?.addEventListener('click', async () => {
        if (!window.confirm(`Delete user '${u.username}' and all their vault data?`)) return;
        try {
          await this.api.deleteAdminUser(u.id);
          this.loadAdminData();
          this.refreshPublicUsers();
          this.showToast('User deleted', u.username);
        } catch (e) { this.showToast('Delete failed', e.message); }
      });
      container.appendChild(row);
    });
  }

  renderAdminInvites(invites) {
    const container = this.dom.adminInvitesList;
    if (!container) return;
    container.innerHTML = '';
    if (invites.length === 0) {
      container.innerHTML = '<p class="hud-form-help" style="margin:0;">No invite codes created yet.</p>';
      return;
    }

    invites.forEach(inv => {
      const row = document.createElement('div');
      row.className = 'hud-admin-row';
      row.innerHTML = `
        <div class="hud-admin-row-info">
          <div class="hud-admin-row-title">${this.escapeHtml(inv.code_prefix)}...</div>
          <div class="hud-admin-row-sub">Uses: ${inv.uses_count} / ${inv.max_uses}${inv.label ? ` • ${this.escapeHtml(inv.label)}` : ''}</div>
        </div>
        <div class="hud-admin-row-actions">
          <button type="button" class="hud-btn hud-btn-danger hud-btn-sm admin-del-inv-btn">Revoke</button>
        </div>
      `;
      row.querySelector('.admin-del-inv-btn')?.addEventListener('click', async () => {
        try {
          await this.api.deleteInvite(inv.id);
          this.loadAdminData();
        } catch (e) { this.showToast('Failed revoking invite', e.message); }
      });
      container.appendChild(row);
    });
  }

  async submitAdminSaveSettings() {
    try {
      const res = await this.api.updateAdminSettings({
        registration_mode: this.dom.adminRegModeSelect?.value,
        default_username: this.dom.adminDefaultUserSelect?.value,
        allow_user_lan_s3: Boolean(this.dom.adminAllowLanS3Checkbox?.checked)
      });
      this.registrationMode = res.registration_mode;
      this.defaultUsername = res.default_username;
      this.updateAuthHeaderUi();
      this.refreshPublicUsers();
      this.showToast('Server policies saved');
    } catch (err) {
      this.showToast('Failed saving policies', err.message);
    }
  }

  async submitAdminCreateUser() {
    const username = this.dom.adminNewUsername?.value.trim() || '';
    const password = this.dom.adminNewPassword?.value || '';
    const role = this.dom.adminNewRole?.value || 'user';
    try {
      await this.api.createAdminUser({ username, password, role });
      if (this.dom.adminNewUsername) this.dom.adminNewUsername.value = '';
      if (this.dom.adminNewPassword) this.dom.adminNewPassword.value = '';
      this.loadAdminData();
      this.refreshPublicUsers();
      this.showToast('User created', username);
    } catch (err) {
      this.showToast('Create user failed', err.message);
    }
  }

  async submitAdminCreateInvite() {
    try {
      const res = await this.api.createInvite({ max_uses: 1, expires_in_days: 7 });
      if (res.invite_code && this.dom.revealedInviteBox && this.dom.revealedInviteInput) {
        this.dom.revealedInviteInput.value = res.invite_code;
        this.dom.revealedInviteBox.style.display = 'flex';
      }
      this.loadAdminData();
      this.showToast('Invite created', 'Copy it before closing Settings.');
    } catch (err) {
      this.showToast('Create invite failed', err.message);
    }
  }

  // Avatar & Utilities
  resetAvatarPreviewInSettings() {
    this.avatarBlobReady = false;
    const canvas = this.dom.avatarCanvas;
    const ctx = canvas?.getContext('2d');
    if (canvas && ctx) {
      ctx.clearRect(0, 0, canvas.width, canvas.height);
      canvas.style.display = 'none';
    }
    if (this.dom.avatarDropHint) this.dom.avatarDropHint.style.display = 'flex';
    if (this.dom.avatarFileInput) this.dom.avatarFileInput.value = '';
    if (
      this.dom.personaAvatarImg &&
      this.dom.personaAvatarImg.style.display !== 'none' &&
      this.dom.personaAvatarImg.complete &&
      this.dom.personaAvatarImg.naturalWidth > 0 &&
      canvas && ctx
    ) {
      try {
        ctx.drawImage(this.dom.personaAvatarImg, 0, 0, 256, 256);
        canvas.style.display = 'block';
        if (this.dom.avatarDropHint) this.dom.avatarDropHint.style.display = 'none';
      } catch (_) {}
    }
  }

  canvasToPngBlob(canvas) {
    return new Promise((resolve, reject) => {
      if (!canvas) return reject(new Error('Avatar canvas not available'));
      canvas.toBlob(blob => (blob ? resolve(blob) : reject(new Error('Failed generating PNG'))), 'image/png');
    });
  }

  handleAvatarFile(file) {
    if (!file || !file.type.startsWith('image/')) {
      this.showToast('Please select a valid image file');
      return;
    }
    const reader = new FileReader();
    reader.onload = (e) => {
      const img = new Image();
      img.onload = () => {
        const canvas = this.dom.avatarCanvas;
        if (!canvas) return;
        const ctx = canvas.getContext('2d');
        const size = 256;
        canvas.width = size;
        canvas.height = size;
        const minDim = Math.min(img.width, img.height);
        const sx = (img.width - minDim) / 2;
        const sy = (img.height - minDim) / 2;
        ctx.clearRect(0, 0, size, size);
        ctx.drawImage(img, sx, sy, minDim, minDim, 0, 0, size, size);
        canvas.style.display = 'block';
        if (this.dom.avatarDropHint) this.dom.avatarDropHint.style.display = 'none';
        this.avatarBlobReady = true;
      };
      img.src = e.target.result;
    };
    reader.readAsDataURL(file);
  }

  async saveAvatar() {
    if (!this.authUser) return this.showToast('Sign in required');
    if (!this.avatarBlobReady || !this.dom.avatarCanvas) {
      return this.showToast('Choose an image first');
    }
    try {
      const blob = await this.canvasToPngBlob(this.dom.avatarCanvas);
      await this.api.uploadAvatar(blob);
      this.avatarBlobReady = false;
      await this.loadData({ silent: true });
      this.showToast('Avatar uploaded');
    } catch (err) {
      this.showToast('Upload failed', err.message);
    }
  }

  async deleteAvatar() {
    if (!this.authUser) return this.showToast('Sign in required');
    try {
      await this.api.deleteAvatar();
      this.avatarBlobReady = false;
      this.resetAvatarPreviewInSettings();
      await this.loadData({ silent: true });
      this.showToast('Avatar removed');
    } catch (err) {
      this.showToast('Remove failed', err.message);
    }
  }

  async copyTextToClipboard(text, message = 'Copied!') {
    try {
      if (navigator.clipboard?.writeText) {
        await navigator.clipboard.writeText(text);
      } else {
        const ta = document.createElement('textarea');
        ta.value = text;
        ta.style.position = 'fixed';
        ta.style.opacity = '0';
        document.body.appendChild(ta);
        ta.select();
        document.execCommand('copy');
        document.body.removeChild(ta);
      }
      this.showToast(message, text);
    } catch (err) {
      this.showToast('Copy failed', String(err));
    }
  }

  showToast(title, body = '') {
    if (!this.dom.toastContainer) return;
    const toast = document.createElement('div');
    toast.className = 'hud-toast';
    toast.innerHTML = `
      <div class="hud-toast-icon">
        <svg viewBox="0 0 24 24" width="20" height="20" fill="none" stroke="currentColor" stroke-width="2">
          <polyline points="20 6 9 17 4 12"/>
        </svg>
      </div>
      <div class="hud-toast-body">
        <span class="hud-toast-title">${this.escapeHtml(title)}</span>
        ${body ? `<span class="hud-toast-msg">${this.escapeHtml(body.slice(0, 60))}${body.length > 60 ? '...' : ''}</span>` : ''}
      </div>
    `;
    this.dom.toastContainer.appendChild(toast);
    setTimeout(() => {
      toast.classList.add('fade-out');
      setTimeout(() => toast.remove(), 300);
    }, 3000);
  }

  openModal(modal) {
    if (!modal) return;
    modal.style.display = 'flex';
    document.body.style.overflow = 'hidden';
  }

  closeModal(modal) {
    if (!modal) return;
    modal.style.display = 'none';
    document.body.style.overflow = '';
  }

  escapeHtml(str) {
    if (!str) return '';
    return String(str)
      .replace(/&/g, '&amp;')
      .replace(/</g, '&lt;')
      .replace(/>/g, '&gt;')
      .replace(/"/g, '&quot;')
      .replace(/'/g, '&#39;');
  }
}

window.addEventListener('DOMContentLoaded', () => {
  const app = new TrophyVaultApp();
  app.init();
});
