/**
 * TrophyVault Web Showcase - Main Application Entrypoint
 * High-performance vanilla ES module dashboard for TrophyVault.
 */

import { TrophyVaultApi, formatPlaytime, getOvrTier, normalizePlatform, generateFallbackBanner, cleanGameTitle, sanitizeHttpUrl } from './api.js';

const PREFS_STORAGE_KEY = 'trophyvault_web_settings';

/**
 * Format trophy unlock timestamp to localized human-readable date
 * @param {number|string|null} ts
 * @returns {string|null}
 */
function formatTrophyUnlockTime(ts) {
  if (!ts) return null;
  let dateObj = null;
  if (typeof ts === 'number') {
    if (ts <= 0) return null;
    const ms = ts > 1e11 ? ts : ts * 1000;
    dateObj = new Date(ms);
  } else if (typeof ts === 'string') {
    const trimmed = ts.trim();
    if (!trimmed) return null;
    const num = Number(trimmed);
    if (!isNaN(num)) {
      if (num <= 0) return null;
      const ms = num > 1e11 ? num : num * 1000;
      dateObj = new Date(ms);
    } else {
      dateObj = new Date(trimmed);
    }
  }
  if (!dateObj || isNaN(dateObj.getTime())) return null;
  return dateObj.toLocaleDateString(undefined, {
    year: 'numeric',
    month: 'short',
    day: 'numeric'
  });
}

class TrophyVaultApp {
  constructor() {
    this.api = new TrophyVaultApi();
    this.games = [];
    this.stats = null;
    this.filteredGames = [];
    
    // UI State with persisted defaults
    this.selectedPlatform = 'all';
    this.perfectOnly = false; // 100% only filter
    this.searchQuery = '';
    this.currentSort = 'playtime_desc';
    this.currentView = 'grid'; // 'grid' | 'table'
    this.selectedModalGame = null;
    this.trophyFilter = 'all'; // 'all' | 'unlocked' | 'locked'

    // Avatar state
    this.avatarBlobReady = false;

    // Share & Embed State
    this.embedTheme = 'blue';
    this.embedFormat = 'passport'; // 'passport' | 'badge' | 'single'
    this.embedAppid = '';

    // Real-time sync & auto-refresh
    this.eventSource = null;
    this.autoRefreshInterval = null;
    this.syncPollTimer = null;
    this.steamSyncActive = false;
    this.recompLauncherSyncActive = false;
    this.cloudRedirectSyncActive = false;
    this.settingsCache = null;

    // Cache DOM Elements
    this.dom = {
      personaChip: document.getElementById('personaChip'),
      personaAvatarImg: document.getElementById('personaAvatarImg'),
      personaInitial: document.getElementById('personaInitial'),
      personaLabel: document.getElementById('personaLabel'),
      personaName: document.getElementById('personaName'),
      syncSteamBtn: document.getElementById('syncSteamBtn'),
      syncSteamBtnText: document.getElementById('syncSteamBtnText'),
      refreshBtn: document.getElementById('refreshBtn'),
      openSettingsModalBtn: document.getElementById('openSettingsModalBtn'),
      openShareModalBtn: document.getElementById('openShareModalBtn'),

      // Hero Stats & Profile Links
      ovrScoreVal: document.getElementById('ovrScoreVal'),
      ovrTierVal: document.getElementById('ovrTierVal'),
      statTotalGames: document.getElementById('statTotalGames'),
      statCompletions: document.getElementById('statCompletions'),
      statCompletionRate: document.getElementById('statCompletionRate'),
      statCompletionFill: document.getElementById('statCompletionFill'),
      statPlaytime: document.getElementById('statPlaytime'),
      profileLinkSteam: document.getElementById('profileLinkSteam'),
      profileLinkRecomp: document.getElementById('profileLinkRecomp'),

      // Library Controls & Filters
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
      emptySyncSteamBtn: document.getElementById('emptySyncSteamBtn'),
      emptyRetryBtn: document.getElementById('emptyRetryBtn'),
      appVersionBadge: document.getElementById('appVersionBadge'),

      // Settings Modal (includes Profile & Avatar)
      settingsModal: document.getElementById('settingsModal'),
      settingsModalCloseBtn: document.getElementById('settingsModalCloseBtn'),
      settingsCancelBtn: document.getElementById('settingsCancelBtn'),
      settingsSaveBtn: document.getElementById('settingsSaveBtn'),
      settingsForceSyncBtn: document.getElementById('settingsForceSyncBtn'),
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
      settingsAdminPassword: document.getElementById('settingsAdminPassword'),

      // Game Modal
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
      previewUrlDisplay: document.getElementById('previewUrlDisplay'),
      previewSpinner: document.getElementById('previewSpinner'),
      passportLiveImg: document.getElementById('passportLiveImg'),
      themeChips: document.getElementById('themeChips'),
      embedFormatSelect: document.getElementById('embedFormatSelect'),
      singleGameGroup: document.getElementById('singleGameGroup'),
      singleGameSelect: document.getElementById('singleGameSelect'),
      ghMarkdownSnippet: document.getElementById('ghMarkdownSnippet'),
      badgeMarkdownSnippet: document.getElementById('badgeMarkdownSnippet'),
      htmlTagSnippet: document.getElementById('htmlTagSnippet'),
      directUrlSnippet: document.getElementById('directUrlSnippet'),

      // Toast
      toastContainer: document.getElementById('toastContainer'),

      // Scroll To Top
      scrollToTopBtn: document.getElementById('scrollToTopBtn'),
    };
  }

  /**
   * Initialize application, restore settings, start sync listeners and load data
   */
  async init() {
    this.loadSavedPreferences();
    this.bindEvents();
    this.initLiveEvents();
    this.initAutoRefresh();
    await this.loadData();
    this.updateShareEmbedConfig();
    this.refreshSettingsStatus();
    this.triggerSteamAutoSync({ auto: true });
    this.triggerRecompLauncherAutoSync({ auto: true });
    this.triggerCloudRedirectAutoSync({ auto: true });
  }

  /**
   * Load saved filter & view settings from localStorage
   */
  loadSavedPreferences() {
    try {
      const raw = localStorage.getItem(PREFS_STORAGE_KEY);
      if (!raw) return;
      const prefs = JSON.parse(raw);
      if (typeof prefs.selectedPlatform === 'string') {
        // Reset removed filter categories if cached in preferences
        if (prefs.selectedPlatform === 'luatools' || prefs.selectedPlatform === 'non-steam' || prefs.selectedPlatform === 'ports') {
          this.selectedPlatform = 'all';
        } else {
          this.selectedPlatform = prefs.selectedPlatform;
        }
      }
      if (typeof prefs.perfectOnly === 'boolean') this.perfectOnly = prefs.perfectOnly;
      if (typeof prefs.currentSort === 'string') this.currentSort = prefs.currentSort;
      if (typeof prefs.currentView === 'string') this.currentView = prefs.currentView;

      // Apply restored values to DOM controls
      if (this.dom.platformFilters) {
        this.dom.platformFilters.querySelectorAll('.hud-filter-btn').forEach(btn => {
          if (btn.id === 'filter100Btn') return;
          btn.classList.toggle('active', (btn.dataset.platform || 'all') === this.selectedPlatform);
        });
      }

      if (this.dom.filter100Btn) {
        this.dom.filter100Btn.classList.toggle('active', this.perfectOnly);
        this.dom.filter100Btn.dataset.perfect = String(this.perfectOnly);
        this.dom.filter100Btn.setAttribute('aria-pressed', String(this.perfectOnly));
      }

      if (this.dom.sortSelect) {
        this.dom.sortSelect.value = this.currentSort;
      }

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

  /**
   * Persist active UI settings to localStorage
   */
  savePreferences() {
    try {
      const prefs = {
        selectedPlatform: this.selectedPlatform,
        perfectOnly: this.perfectOnly,
        currentSort: this.currentSort,
        currentView: this.currentView,
      };
      localStorage.setItem(PREFS_STORAGE_KEY, JSON.stringify(prefs));
    } catch (e) {
      console.warn('[TrophyVault] Error saving preferences:', e);
    }
  }

  /**
   * Bind DOM event handlers
   */
  bindEvents() {
    // Sync Steam button
    this.dom.syncSteamBtn?.addEventListener('click', () => {
      const cachedPass = sessionStorage.getItem('trophyvault_admin_pass') || '';
      this.triggerSteamAutoSync({ auto: false, force: Boolean(cachedPass), password: cachedPass });
    });

    // Refresh button
    this.dom.refreshBtn?.addEventListener('click', () => {
      this.loadData();
    });

    // Empty state actions
    this.dom.emptySyncSteamBtn?.addEventListener('click', () => {
      const cachedPass = sessionStorage.getItem('trophyvault_admin_pass') || '';
      this.triggerSteamAutoSync({ auto: false, force: Boolean(cachedPass), password: cachedPass });
    });

    this.dom.emptyRetryBtn?.addEventListener('click', () => {
      this.loadData();
    });

    // Settings Modal triggers
    this.dom.openSettingsModalBtn?.addEventListener('click', () => this.openSettingsModal());
    this.dom.settingsModalCloseBtn?.addEventListener('click', () => this.closeModal(this.dom.settingsModal));
    this.dom.settingsCancelBtn?.addEventListener('click', () => this.closeModal(this.dom.settingsModal));
    this.dom.settingsSaveBtn?.addEventListener('click', () => this.saveSettings());
    this.dom.settingsForceSyncBtn?.addEventListener('click', () => this.forceSyncFromSettingsModal());
    this.dom.settingsForceSyncRlBtn?.addEventListener('click', () => this.forceSyncRecompLauncherFromSettingsModal());
    this.dom.settingsForceSyncCrBtn?.addEventListener('click', () => this.forceSyncCloudRedirectFromSettingsModal());

    // Real-time search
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

    // Platform filter buttons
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

    // 100% Only Filter Toggle Button
    this.dom.filter100Btn?.addEventListener('click', () => {
      this.perfectOnly = !this.perfectOnly;
      this.dom.filter100Btn.classList.toggle('active', this.perfectOnly);
      this.dom.filter100Btn.dataset.perfect = String(this.perfectOnly);
      this.dom.filter100Btn.setAttribute('aria-pressed', String(this.perfectOnly));
      this.savePreferences();
      this.applyFilterAndSort();
    });

    // Sort selector
    this.dom.sortSelect?.addEventListener('change', (e) => {
      this.currentSort = e.target.value;
      this.savePreferences();
      this.applyFilterAndSort();
    });

    // View mode toggle
    this.dom.viewGridBtn?.addEventListener('click', () => this.setViewMode('grid'));
    this.dom.viewTableBtn?.addEventListener('click', () => this.setViewMode('table'));

    // Avatar File chooser and drag & drop (embedded in Settings Modal)
    this.dom.avatarChooseFileBtn?.addEventListener('click', () => {
      this.dom.avatarFileInput?.click();
    });
    this.dom.avatarDropZone?.addEventListener('click', (e) => {
      if (e.target.tagName !== 'BUTTON') {
        this.dom.avatarFileInput?.click();
      }
    });
    this.dom.avatarFileInput?.addEventListener('change', (e) => {
      if (e.target.files && e.target.files[0]) {
        this.handleAvatarFile(e.target.files[0]);
      }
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
      if (e.dataTransfer.files && e.dataTransfer.files[0]) {
        this.handleAvatarFile(e.dataTransfer.files[0]);
      }
    });

    // Save avatar
    this.dom.avatarSaveBtn?.addEventListener('click', () => this.saveAvatar());

    // Remove avatar
    this.dom.avatarDeleteBtn?.addEventListener('click', () => this.deleteAvatar());

    // Modals: Open Share & Embed
    this.dom.openShareModalBtn?.addEventListener('click', () => {
      this.openModal(this.dom.shareModal);
      this.updateShareEmbedConfig();
    });

    // Modals: Close handlers
    this.dom.gameModalCloseBtn?.addEventListener('click', () => this.closeModal(this.dom.gameModal));
    this.dom.shareModalCloseBtn?.addEventListener('click', () => this.closeModal(this.dom.shareModal));

    // Close modal on backdrop click
    [this.dom.gameModal, this.dom.shareModal, this.dom.settingsModal].forEach(modal => {
      modal?.addEventListener('click', (e) => {
        if (e.target === modal) this.closeModal(modal);
      });
    });

    // Close modal on Escape key
    document.addEventListener('keydown', (e) => {
      if (e.key === 'Escape') {
        if (this.dom.gameModal && this.dom.gameModal.style.display !== 'none') this.closeModal(this.dom.gameModal);
        if (this.dom.shareModal && this.dom.shareModal.style.display !== 'none') this.closeModal(this.dom.shareModal);
        if (this.dom.settingsModal && this.dom.settingsModal.style.display !== 'none') this.closeModal(this.dom.settingsModal);
      }
    });

    // Trophy filter pills in Game Detail Modal
    this.dom.modalTrophyFilterPills?.addEventListener('click', (e) => {
      const pill = e.target.closest('.pill');
      if (!pill) return;
      this.dom.modalTrophyFilterPills.querySelectorAll('.pill').forEach(p => p.classList.remove('active'));
      pill.classList.add('active');
      this.trophyFilter = pill.dataset.filter || 'all';
      this.renderModalTrophies();
    });

    // Share Modal: Theme Chips
    this.dom.themeChips?.addEventListener('click', (e) => {
      const chip = e.target.closest('.hud-theme-chip');
      if (!chip) return;
      this.dom.themeChips.querySelectorAll('.hud-theme-chip').forEach(c => c.classList.remove('active'));
      chip.classList.add('active');
      this.embedTheme = chip.dataset.theme;
      this.updateShareEmbedConfig();
    });

    // Share Modal: Format selector
    this.dom.embedFormatSelect?.addEventListener('change', (e) => {
      this.embedFormat = e.target.value;
      if (this.dom.singleGameGroup) {
        this.dom.singleGameGroup.style.display = this.embedFormat === 'single' ? 'flex' : 'none';
      }
      this.updateShareEmbedConfig();
    });

    // Share Modal: Target Game selector
    this.dom.singleGameSelect?.addEventListener('change', (e) => {
      this.embedAppid = e.target.value;
      this.updateShareEmbedConfig();
    });

    // Share Modal: Copy buttons
    document.querySelectorAll('.hud-copy-btn').forEach(btn => {
      btn.addEventListener('click', () => {
        const targetId = btn.dataset.target;
        let inputEl = null;
        if (targetId === 'ghMarkdown') inputEl = this.dom.ghMarkdownSnippet;
        if (targetId === 'badgeMarkdown') inputEl = this.dom.badgeMarkdownSnippet;
        if (targetId === 'htmlTag') inputEl = this.dom.htmlTagSnippet;
        if (targetId === 'directUrl') inputEl = this.dom.directUrlSnippet;

        if (inputEl && inputEl.value) {
          this.copyTextToClipboard(inputEl.value, `Copied ${targetId} snippet!`);
        }
      });
    });

    // Scroll To Top Button
    const scrollToTopBtn = this.dom.scrollToTopBtn || document.getElementById('scrollToTopBtn');
    if (scrollToTopBtn) {
      window.addEventListener('scroll', () => {
        scrollToTopBtn.classList.toggle('is-visible', window.scrollY > 250);
      }, { passive: true });

      scrollToTopBtn.addEventListener('click', () => {
        window.scrollTo({ top: 0, behavior: 'smooth' });
      });
    }
  }

  /**
   * Connect to Server-Sent Events endpoint for real-time library updates
   */
  initLiveEvents() {
    if (typeof window === 'undefined' || typeof window.EventSource === 'undefined') {
      console.warn('[TrophyVault] EventSource not supported by browser.');
      return;
    }

    if (this.eventSource) {
      try {
        this.eventSource.close();
      } catch (_) {}
      this.eventSource = null;
    }

    try {
      const source = new EventSource('/api/events');
      this.eventSource = source;

      source.addEventListener('update', () => {
        this.loadData({ silent: true });
        this.refreshSettingsStatus();
        if (this.steamSyncActive) {
          this.setSteamSyncUiState(false);
          this.showToast('Steam library synced!', 'Dashboard refreshed with latest data.');
        }
        if (this.recompLauncherSyncActive) {
          this.recompLauncherSyncActive = false;
          this.showToast('RecompLauncher profile synced!', 'Dashboard refreshed with latest data.');
        }
        if (this.cloudRedirectSyncActive) {
          this.cloudRedirectSyncActive = false;
          this.showToast('CloudRedirect S3 synced!', 'Dashboard refreshed with latest data.');
        }
      });

      source.addEventListener('message', (event) => {
        if (event.data === 'refresh' || event.data === 'update') {
          this.loadData({ silent: true });
          this.refreshSettingsStatus();
          if (this.steamSyncActive) {
            this.setSteamSyncUiState(false);
            this.showToast('Steam library synced!', 'Dashboard refreshed with latest data.');
          }
          if (this.recompLauncherSyncActive) {
            this.recompLauncherSyncActive = false;
            this.showToast('RecompLauncher profile synced!', 'Dashboard refreshed with latest data.');
          }
          if (this.cloudRedirectSyncActive) {
            this.cloudRedirectSyncActive = false;
            this.showToast('CloudRedirect S3 synced!', 'Dashboard refreshed with latest data.');
          }
        }
      });

      source.onerror = (err) => {
        // EventSource will automatically attempt reconnection.
        // If readyState is CLOSED (2), we log without crashing.
        if (source.readyState === EventSource.CLOSED) {
          console.debug('[TrophyVault] Live events SSE closed. Background auto-refresh active.');
        } else {
          console.debug('[TrophyVault] Live events SSE reconnecting...');
        }
      };
    } catch (err) {
      console.warn('[TrophyVault] Failed to initialize live events SSE:', err);
    }
  }

  /**
   * Setup background interval for periodic auto-refresh every 30 seconds
   */
  initAutoRefresh() {
    if (this.autoRefreshInterval) {
      clearInterval(this.autoRefreshInterval);
    }
    this.autoRefreshInterval = setInterval(() => {
      this.loadData({ silent: true });
    }, 30000);
  }

  /**
   * Fetch data from TrophyVault REST endpoints
   */
  async loadData({ silent = false } = {}) {
    if (!silent && this.dom.refreshBtn) {
      this.dom.refreshBtn.classList.add('loading');
    }

    try {
      const [health, stats, games] = await Promise.all([
        this.api.getHealth(),
        this.api.getStats(),
        this.api.getGames()
      ]);

      if (this.dom.appVersionBadge) {
        const rawVer = health?.version ? String(health.version).trim() : '0.3.3';
        this.dom.appVersionBadge.textContent = rawVer.startsWith('v') ? rawVer : `v${rawVer}`;
      }

      this.games = Array.isArray(games) ? games.map(g => ({
        ...g,
        name: cleanGameTitle(g.name)
      })) : [];
      this.stats = stats;

      this.renderHeaderAndHero();
      this.populateSingleGameDropdown();
      this.applyFilterAndSort();
    } catch (err) {
      console.error('[TrophyVault] Error loading data:', err);
      if (!silent) {
        this.showToast('Failed to load library data', 'error');
      }
    } finally {
      if (!silent && this.dom.refreshBtn) {
        this.dom.refreshBtn.classList.remove('loading');
      }
    }
  }

  /**
   * Update header persona name, initial, and slogan
   */
  updatePersonaHeader(username, slogan) {
    const persona = (username || '').trim() || 'MOHANDL3G';
    if (this.dom.personaName) this.dom.personaName.textContent = persona;
    if (this.dom.personaInitial) this.dom.personaInitial.textContent = persona.charAt(0).toUpperCase();

    // Slogan display: default to empty/hidden if not provided or empty string
    if (this.dom.personaLabel) {
      const cleanSlogan = (slogan || '').trim();
      if (cleanSlogan.length > 0) {
        this.dom.personaLabel.textContent = cleanSlogan.toUpperCase();
        this.dom.personaLabel.style.display = 'block';
      } else {
        this.dom.personaLabel.textContent = '';
        this.dom.personaLabel.style.display = 'none';
      }
    }
  }

  /**
   * Render Header Persona & Hero Stats Banner
   */
  renderHeaderAndHero() {
    const games = this.games;
    const stats = this.stats || {};

    this.updatePersonaHeader(
      stats.username || stats.persona_name || stats.personaName,
      stats.slogan
    );

    // Avatar image loading with initial fallback
    if (this.dom.personaAvatarImg) {
      this.dom.personaAvatarImg.src = `/api/avatar?t=${Date.now()}`;
      this.dom.personaAvatarImg.onload = () => {
        this.dom.personaAvatarImg.style.display = 'block';
        if (this.dom.personaInitial) this.dom.personaInitial.style.display = 'none';
      };
      this.dom.personaAvatarImg.onerror = () => {
        this.dom.personaAvatarImg.style.display = 'none';
        if (this.dom.personaInitial) this.dom.personaInitial.style.display = 'block';
      };
    }

    // Stats calculation
    const totalGames = stats.total_games ?? stats.total_configs ?? games.length;
    const completedGames = stats.perfect_games ?? games.filter(g => g.platinum || g.pct === 100).length;
    
    let completionRate = 0;
    if (stats.completion_rate !== undefined) {
      completionRate = Number(stats.completion_rate);
    } else if (totalGames > 0) {
      completionRate = (completedGames / totalGames) * 100;
    }

    let playtimeMinutes = stats.total_playtime_minutes;
    if (playtimeMinutes === undefined) {
      playtimeMinutes = games.reduce((acc, g) => acc + (g.playtime_minutes || 0), 0);
    }

    // OVR score
    let ovr = stats.ovr_score;
    if (ovr === undefined || ovr === 0) {
      ovr = Math.min(99, Math.round((completionRate * 0.8) + (completedGames * 3) + 15));
    }

    // Populate DOM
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
    if (this.dom.profileLinkSteam && safeSteamUrl) this.dom.profileLinkSteam.href = safeSteamUrl;
    if (this.dom.profileLinkRecomp && safeRecompUrl) this.dom.profileLinkRecomp.href = safeRecompUrl;
  }

  /**
   * Apply filters and sorting to the unified games collection
   */
  applyFilterAndSort() {
    let result = [...this.games];

    // Filter by platform
    if (this.selectedPlatform !== 'all') {
      result = result.filter(g => {
        const norm = normalizePlatform(g.platform, g.source).toLowerCase();
        return norm === this.selectedPlatform;
      });
    }

    // Filter by 100% Only
    if (this.perfectOnly) {
      result = result.filter(g => g.platinum === true || g.pct === 100 || (g.unlocked === g.total && g.total > 0));
    }

    // Filter by search query
    if (this.searchQuery) {
      result = result.filter(g => {
        const nameMatch = (g.name || '').toLowerCase().includes(this.searchQuery);
        const appidMatch = (g.appid || '').toString().toLowerCase().includes(this.searchQuery);
        return nameMatch || appidMatch;
      });
    }

    // Sort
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

  /**
   * Render the games library in current view mode
   */
  renderLibrary() {
    const count = this.filteredGames.length;
    if (this.dom.libraryCountBadge) {
      if (this.perfectOnly) {
        this.dom.libraryCountBadge.textContent = `${count} ${count === 1 ? 'PERFECT TITLE' : 'PERFECT TITLES'}`;
      } else {
        this.dom.libraryCountBadge.textContent = `${count} ${count === 1 ? 'GAME' : 'GAMES'}`;
      }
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

  /**
   * Resolve banner image URL for a game card/modal (cover_url -> Steam header -> fallback SVG)
   */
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

  /**
   * Render Grid View cards
   */
  renderGamesGrid() {
    if (!this.dom.gamesGrid) return;
    this.dom.gamesGrid.innerHTML = '';

    this.filteredGames.forEach(game => {
      const card = document.createElement('div');
      card.className = 'hud-game-card';
      card.setAttribute('role', 'button');
      card.setAttribute('tabindex', '0');

      const isCompleted = game.platinum === true || game.pct === 100 || (game.unlocked === game.total && game.total > 0);
      if (isCompleted) {
        card.classList.add('is-perfect');
      }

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

  /**
   * Render Table View rows
   */
  renderGamesTable() {
    if (!this.dom.gamesTableBody) return;
    this.dom.gamesTableBody.innerHTML = '';

    this.filteredGames.forEach(game => {
      const row = document.createElement('tr');
      const isCompleted = game.platinum === true || game.pct === 100 || (game.unlocked === game.total && game.total > 0);
      if (isCompleted) {
        row.classList.add('is-perfect');
      }

      const bannerUrl = this.getGameBannerUrl(game);

      let statusBadge = '<span class="table-status-pill status-in-progress">In Progress</span>';
      if (isCompleted) {
        statusBadge = '<span class="table-status-pill status-completed">100% Complete</span>';
      } else if (!game.unlocked || game.unlocked === 0) {
        statusBadge = '<span class="table-status-pill status-not-started">Not Started</span>';
      }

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
        <td class="col-action">
          <button class="hud-btn hud-btn-outline" style="padding: 3px 8px; font-size: 0.72rem;">Inspect</button>
        </td>
      `;

      const img = row.querySelector('.table-game-thumb');
      img.addEventListener('error', () => {
        img.src = generateFallbackBanner(game.name, game.platform);
      });

      row.addEventListener('click', () => this.openGameModal(game));
      this.dom.gamesTableBody.appendChild(row);
    });
  }

  /**
   * Set grid vs table view mode
   */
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

  /**
   * Open Game Detail Modal and fetch trophy manifest
   * @param {string|number|object} gameOrId - Game object or game identifier
   */
  async openGameModal(gameOrId) {
    let game = null;
    let gameId = null;

    if (typeof gameOrId === 'object' && gameOrId !== null) {
      game = gameOrId;
      gameId = game.id || game.appid;
    } else if (typeof gameOrId === 'string' || typeof gameOrId === 'number') {
      gameId = String(gameOrId);
      game = this.games.find(g => String(g.id) === gameId || String(g.appid) === gameId) || null;
    }

    if (!game) {
      game = {
        id: gameId,
        appid: gameId,
        name: 'Game Details',
        platform: 'Unknown',
        playtime_minutes: 0,
        pct: 0,
        unlocked: 0,
        total: 0,
        trophies: []
      };
    }

    this.selectedModalGame = game;
    this.trophyFilter = 'all';

    // Reset trophy filter pills
    if (this.dom.modalTrophyFilterPills) {
      this.dom.modalTrophyFilterPills.querySelectorAll('.pill').forEach(p => {
        p.classList.toggle('active', p.dataset.filter === 'all');
      });
    }

    // Set Header Banner
    const bannerUrl = this.getGameBannerUrl(game);

    if (this.dom.modalGameBanner) {
      const safeCssUrl = bannerUrl.replace(/['"()\\\r\n]/g, (ch) => encodeURIComponent(ch));
      this.dom.modalGameBanner.style.backgroundImage = `url('${safeCssUrl}')`;
    }
    if (this.dom.modalGamePlatform) {
      this.dom.modalGamePlatform.textContent = normalizePlatform(game.platform, game.source).toUpperCase();
    }
    if (this.dom.modalGameTitle) {
      this.dom.modalGameTitle.textContent = game.name;
    }
    if (this.dom.modalGameAppid) {
      if (game.appid) {
        this.dom.modalGameAppid.textContent = `AppID: ${game.appid}`;
      } else if (game.source === 'recomplauncher' && game.id) {
        this.dom.modalGameAppid.textContent = `RecompLauncher: ${String(game.id).replace(/^recomp:/, '')}`;
      } else {
        this.dom.modalGameAppid.textContent = 'AppID: N/A';
      }
    }
    if (this.dom.modalGamePlaytime) {
      this.dom.modalGamePlaytime.textContent = `Playtime: ${formatPlaytime(game.playtime_minutes)}`;
    }
    const lastPlayedStr = game.last_played > 0 ? formatTrophyUnlockTime(game.last_played) : null;
    if (this.dom.modalGameLastPlayed && this.dom.modalGameLastPlayedBullet) {
      if (lastPlayedStr) {
        this.dom.modalGameLastPlayed.textContent = `Last Played: ${lastPlayedStr}`;
        this.dom.modalGameLastPlayed.style.display = 'inline';
        this.dom.modalGameLastPlayedBullet.style.display = 'inline';
      } else {
        this.dom.modalGameLastPlayed.textContent = '';
        this.dom.modalGameLastPlayed.style.display = 'none';
        this.dom.modalGameLastPlayedBullet.style.display = 'none';
      }
    }

    // Stats bar
    if (this.dom.modalGamePct) this.dom.modalGamePct.textContent = `${game.pct || 0}%`;
    if (this.dom.modalGameTrophies) this.dom.modalGameTrophies.textContent = `${game.unlocked || 0} / ${game.total || 0}`;
    if (this.dom.modalGameStatus) {
      const isPerfect = game.platinum === true || game.pct === 100;
      this.dom.modalGameStatus.textContent = isPerfect ? '100% Perfect' : (game.unlocked > 0 ? 'In Progress' : 'Not Started');
      this.dom.modalGameStatus.style.color = isPerfect ? 'var(--gold)' : 'var(--cyan)';
    }
    if (this.dom.modalGameProgressFill) {
      this.dom.modalGameProgressFill.style.width = `${game.pct || 0}%`;
    }

    // Open modal immediately
    this.openModal(this.dom.gameModal);

    // Initial render or loading indicator
    if (game.trophies && game.trophies.length > 0) {
      this.renderModalTrophies();
    } else {
      if (this.dom.modalTrophiesList) {
        this.dom.modalTrophiesList.innerHTML = `
          <div class="hud-trophies-loading">
            <div class="preview-spinner" style="width: 24px; height: 24px; border-width: 2px;"></div>
            <span>Loading trophy manifest...</span>
          </div>
        `;
      }
    }

    // Fetch individual trophies from GET /api/games/${gameId}/trophies
    const lookupId = game.id || game.appid || gameId;
    if (lookupId) {
      try {
        let res = await fetch(`/api/games/${encodeURIComponent(lookupId)}/trophies`, {
          cache: 'no-store',
          headers: { 'Accept': 'application/json' }
        });

        // Fallback to appid if lookupId was game.id and returned 404
        if (!res.ok && res.status === 404 && game.appid && game.appid !== lookupId) {
          res = await fetch(`/api/games/${encodeURIComponent(game.appid)}/trophies`, {
            cache: 'no-store',
            headers: { 'Accept': 'application/json' }
          });
        }

        if (res.ok) {
          const data = await res.json();
          const trophies = Array.isArray(data) ? data : (data.trophies || []);
          game.trophies = trophies;
          game.trophiesLoaded = true;

          // Update header stats with actual trophy counts if defined
          if (trophies.length > 0) {
            const unlockedCount = trophies.filter(t => Boolean(t.unlocked_time || t.unlocked)).length;
            game.total = trophies.length;
            game.unlocked = unlockedCount;
            game.pct = Math.round((unlockedCount / trophies.length) * 100);
            if (this.dom.modalGamePct) this.dom.modalGamePct.textContent = `${game.pct}%`;
            if (this.dom.modalGameTrophies) this.dom.modalGameTrophies.textContent = `${game.unlocked} / ${game.total}`;
            if (this.dom.modalGameProgressFill) this.dom.modalGameProgressFill.style.width = `${game.pct}%`;
            if (this.dom.modalGameStatus) {
              const isPerfect = game.platinum === true || game.pct === 100;
              this.dom.modalGameStatus.textContent = isPerfect ? '100% Perfect' : (game.unlocked > 0 ? 'In Progress' : 'Not Started');
              this.dom.modalGameStatus.style.color = isPerfect ? 'var(--gold)' : 'var(--cyan)';
            }
          }
        } else {
          console.warn(`[TrophyVault] /api/games/${lookupId}/trophies returned HTTP ${res.status}`);
          if (!game.trophies) game.trophies = [];
        }
      } catch (err) {
        console.warn(`[TrophyVault] Error fetching trophies for ${lookupId}:`, err);
        if (!game.trophies) game.trophies = [];
      }
    } else {
      if (!game.trophies) game.trophies = [];
    }

    // Re-render modal trophies if this game is still the active modal
    if (this.selectedModalGame && (this.selectedModalGame.id === game.id || this.selectedModalGame.appid === game.appid)) {
      this.renderModalTrophies();
    }
  }

  /**
   * Render trophy manifest inside the Game Detail Modal
   */
  renderModalTrophies() {
    if (!this.dom.modalTrophiesList || !this.selectedModalGame) return;
    const game = this.selectedModalGame;
    const trophies = game.trophies || [];

    const unlockedCount = trophies.filter(t => Boolean(t.unlocked_time || t.unlocked)).length;
    const lockedCount = trophies.length - unlockedCount;

    if (this.dom.countAllTrophies) this.dom.countAllTrophies.textContent = trophies.length;
    if (this.dom.countUnlockedTrophies) this.dom.countUnlockedTrophies.textContent = unlockedCount;
    if (this.dom.countLockedTrophies) this.dom.countLockedTrophies.textContent = lockedCount;

    this.dom.modalTrophiesList.innerHTML = '';

    // Empty state if title has no achievements or trophies defined
    if (trophies.length === 0) {
      this.dom.modalTrophiesList.innerHTML = `
        <div class="hud-trophies-empty">
          <div class="empty-icon">🏆</div>
          <p class="empty-title">No Trophies Defined</p>
          <p class="empty-desc">This title does not have any achievement or trophy manifest entries registered.</p>
        </div>
      `;
      return;
    }

    let filtered = trophies;
    if (this.trophyFilter === 'unlocked') {
      filtered = trophies.filter(t => Boolean(t.unlocked_time || t.unlocked));
    } else if (this.trophyFilter === 'locked') {
      filtered = trophies.filter(t => !t.unlocked_time && !t.unlocked);
    }

    // Filter empty state
    if (filtered.length === 0) {
      this.dom.modalTrophiesList.innerHTML = `
        <div class="hud-trophies-empty">
          <p class="empty-title">No Trophies Found</p>
          <p class="empty-desc">No trophies match the "${this.escapeHtml(this.trophyFilter)}" filter.</p>
        </div>
      `;
      return;
    }

    filtered.forEach(trophy => {
      const isUnlocked = Boolean(trophy.unlocked_time || trophy.unlocked);
      const formattedDate = formatTrophyUnlockTime(trophy.unlocked_time);

      const card = document.createElement('div');
      card.className = `hud-trophy-card hud-trophy-item ${isUnlocked ? 'unlocked' : 'locked'}`;

      card.innerHTML = `
        <div class="trophy-info">
          <div class="trophy-top-line">
            <span class="trophy-name">${this.escapeHtml(trophy.name || trophy.title || 'Trophy')}</span>
            <span class="trophy-status-badge ${isUnlocked ? 'status-unlocked' : 'status-locked'}">
              ${isUnlocked ? `
                <svg class="trophy-status-icon check-icon" viewBox="0 0 24 24" width="13" height="13" fill="currentColor">
                  <path d="M9 16.17L4.83 12l-1.42 1.41L9 19 21 7l-1.41-1.41z"/>
                </svg>
                <span>Unlocked${formattedDate ? ` (${formattedDate})` : ''}</span>
              ` : `
                <svg class="trophy-status-icon lock-icon" viewBox="0 0 24 24" width="13" height="13" fill="currentColor">
                  <path d="M18 8h-1V6c0-2.76-2.24-5-5-5S7 3.24 7 6v2H6c-1.1 0-2 .9-2 2v10c0 1.1.9 2 2 2h12c1.1 0 2-.9 2-2V10c0-1.1-.9-2-2-2zm-6 9c-1.1 0-2-.9-2-2s.9-2 2-2 2 .9 2 2-.9 2-2 2zm3.1-9H8.9V6c0-1.71 1.39-3.1 3.1-3.1 1.71 0 3.1 1.39 3.1 3.1v2z"/>
                </svg>
                <span>Locked</span>
              `}
            </span>
          </div>
          <div class="trophy-desc">${this.escapeHtml(trophy.description || 'No description available')}</div>
        </div>
      `;

      this.dom.modalTrophiesList.appendChild(card);
    });
  }

  /**
   * Populate target game selector for Single Game Embed
   */
  populateSingleGameDropdown() {
    if (!this.dom.singleGameSelect) return;
    this.dom.singleGameSelect.innerHTML = '';

    this.games.forEach((game, index) => {
      const opt = document.createElement('option');
      opt.value = game.appid || game.id || String(index);
      opt.textContent = `${game.name} (${normalizePlatform(game.platform, game.source)})`;
      this.dom.singleGameSelect.appendChild(opt);
    });

    if (this.games.length > 0 && !this.embedAppid) {
      this.embedAppid = this.games[0].appid || this.games[0].id || '';
    }
  }

  /**
   * Update Share & Embed live preview image and code snippets
   */
  updateShareEmbedConfig() {
    const origin = window.location.origin || 'http://localhost:5050';
    let path = '';

    if (this.embedFormat === 'badge') {
      path = `/api/badge.svg?theme=${this.embedTheme}`;
    } else if (this.embedFormat === 'single') {
      const appid = this.dom.singleGameSelect?.value || this.embedAppid || '';
      path = `/api/passport.svg?theme=${this.embedTheme}&mode=single&appid=${encodeURIComponent(appid)}`;
    } else {
      path = `/api/passport.svg?theme=${this.embedTheme}&mode=passport`;
    }

    const fullUrl = `${origin}${path}`;
    const homeUrl = `${origin}/`;

    if (this.dom.previewUrlDisplay) {
      this.dom.previewUrlDisplay.textContent = path;
    }

    // Update Live Image
    if (this.dom.passportLiveImg) {
      if (this.dom.previewSpinner) this.dom.previewSpinner.style.display = 'flex';
      this.dom.passportLiveImg.style.opacity = '0.3';

      const tempImg = new Image();
      tempImg.onload = () => {
        this.dom.passportLiveImg.src = fullUrl;
        this.dom.passportLiveImg.style.opacity = '1';
        if (this.dom.previewSpinner) this.dom.previewSpinner.style.display = 'none';
      };
      tempImg.onerror = () => {
        this.dom.passportLiveImg.src = fullUrl;
        this.dom.passportLiveImg.style.opacity = '1';
        if (this.dom.previewSpinner) this.dom.previewSpinner.style.display = 'none';
      };
      tempImg.src = fullUrl;
    }

    // Code Snippets
    if (this.dom.ghMarkdownSnippet) {
      this.dom.ghMarkdownSnippet.value = `[![TrophyVault](${fullUrl})](${homeUrl})`;
    }
    if (this.dom.badgeMarkdownSnippet) {
      const badgeUrl = `${origin}/api/badge.svg?theme=${this.embedTheme}`;
      this.dom.badgeMarkdownSnippet.value = `[![TrophyVault Badge](${badgeUrl})](${homeUrl})`;
    }
    if (this.dom.htmlTagSnippet) {
      this.dom.htmlTagSnippet.value = `<img src="${fullUrl}" alt="TrophyVault Passport" />`;
    }
    if (this.dom.directUrlSnippet) {
      this.dom.directUrlSnippet.value = fullUrl;
    }
  }

  /**
   * Copy string to clipboard and trigger toast
   */
  async copyTextToClipboard(text, message = 'Copied to clipboard!') {
    try {
      if (navigator.clipboard && navigator.clipboard.writeText) {
        await navigator.clipboard.writeText(text);
      } else {
        // Fallback for non-https or older browser contexts
        const textarea = document.createElement('textarea');
        textarea.value = text;
        textarea.style.position = 'fixed';
        textarea.style.opacity = '0';
        document.body.appendChild(textarea);
        textarea.select();
        document.execCommand('copy');
        document.body.removeChild(textarea);
      }
      this.showToast(message, text);
    } catch (err) {
      console.warn('[TrophyVault] Clipboard write failed:', err);
      this.showToast('Failed to copy to clipboard', String(err));
    }
  }

  /**
   * Display interactive toast notification
   */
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
        ${body ? `<span class="hud-toast-msg">${this.escapeHtml(body.slice(0, 50))}${body.length > 50 ? '...' : ''}</span>` : ''}
      </div>
    `;

    this.dom.toastContainer.appendChild(toast);

    setTimeout(() => {
      toast.classList.add('fade-out');
      setTimeout(() => toast.remove(), 300);
    }, 3000);
  }

  /**
   * Modal management
   */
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

  /**
   * Reset/populate the embedded avatar crop canvas inside Settings Modal
   */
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

    // If an avatar is currently loaded on the page, draw it as the initial canvas preview
    if (
      this.dom.personaAvatarImg &&
      this.dom.personaAvatarImg.style.display !== 'none' &&
      this.dom.personaAvatarImg.complete &&
      this.dom.personaAvatarImg.naturalWidth > 0
    ) {
      try {
        if (canvas && ctx) {
          ctx.drawImage(this.dom.personaAvatarImg, 0, 0, 256, 256);
          canvas.style.display = 'block';
          if (this.dom.avatarDropHint) this.dom.avatarDropHint.style.display = 'none';
        }
      } catch (_) {}
    }
  }

  /**
   * Convert canvas contents to PNG Blob
   */
  canvasToPngBlob(canvas) {
    return new Promise((resolve, reject) => {
      if (!canvas) {
        reject(new Error('Avatar canvas not available'));
        return;
      }
      canvas.toBlob((blob) => {
        if (!blob) {
          reject(new Error('Failed to generate image blob'));
        } else {
          resolve(blob);
        }
      }, 'image/png');
    });
  }

  /**
   * Process and auto-fit selected avatar file to square canvas
   */
  handleAvatarFile(file) {
    if (!file || !file.type.startsWith('image/')) {
      this.showToast('Please select a valid image file', 'error');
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

        // Auto center-crop and fit to square canvas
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

  /**
   * Upload and save custom profile avatar from Settings Modal
   */
  async saveAvatar() {
    const password = this.dom.settingsAdminPassword?.value.trim();
    if (!password) {
      this.showToast('Admin Password required', 'Enter Admin Password to upload avatar.');
      this.dom.settingsAdminPassword?.focus();
      return;
    }

    if (!this.avatarBlobReady || !this.dom.avatarCanvas) {
      this.showToast('Please choose an image file first', 'Select or drop an image before uploading.');
      return;
    }

    const saveBtn = this.dom.avatarSaveBtn;
    if (saveBtn) {
      saveBtn.disabled = true;
      saveBtn.textContent = 'Uploading...';
    }

    try {
      const blob = await this.canvasToPngBlob(this.dom.avatarCanvas);
      await this.api.uploadAvatar(blob, password);
      sessionStorage.setItem('trophyvault_admin_pass', password);
      this.avatarBlobReady = false;

      if (this.dom.personaAvatarImg) {
        this.dom.personaAvatarImg.src = `/api/avatar?t=${Date.now()}`;
        this.dom.personaAvatarImg.style.display = 'block';
        if (this.dom.personaInitial) this.dom.personaInitial.style.display = 'none';
      }

      this.showToast('Avatar updated successfully!');
      this.refreshSettingsStatus();
      this.updateShareEmbedConfig();
    } catch (err) {
      console.error('[TrophyVault] Upload avatar failed:', err);
      this.showToast('Failed to upload avatar', err.message || 'Check Admin Password');
    } finally {
      if (saveBtn) {
        saveBtn.disabled = false;
        saveBtn.textContent = 'Upload Avatar';
      }
    }
  }

  /**
   * Delete custom profile avatar from Settings Modal
   */
  async deleteAvatar() {
    const password = this.dom.settingsAdminPassword?.value.trim();
    if (!password) {
      this.showToast('Admin Password required', 'Enter Admin Password to remove avatar.');
      this.dom.settingsAdminPassword?.focus();
      return;
    }

    const delBtn = this.dom.avatarDeleteBtn;
    if (delBtn) {
      delBtn.disabled = true;
      delBtn.textContent = 'Removing...';
    }

    try {
      await this.api.deleteAvatar(password);
      sessionStorage.setItem('trophyvault_admin_pass', password);
      this.avatarBlobReady = false;

      if (this.dom.personaAvatarImg) {
        this.dom.personaAvatarImg.style.display = 'none';
      }
      if (this.dom.personaInitial) {
        this.dom.personaInitial.style.display = 'block';
      }
      const canvas = this.dom.avatarCanvas;
      const ctx = canvas?.getContext('2d');
      if (canvas && ctx) {
        ctx.clearRect(0, 0, canvas.width, canvas.height);
        canvas.style.display = 'none';
      }
      if (this.dom.avatarDropHint) this.dom.avatarDropHint.style.display = 'flex';
      if (this.dom.avatarFileInput) this.dom.avatarFileInput.value = '';

      this.showToast('Custom avatar removed successfully');
      this.refreshSettingsStatus();
      this.updateShareEmbedConfig();
    } catch (err) {
      console.error('[TrophyVault] Delete avatar failed:', err);
      this.showToast('Failed to remove avatar', err.message || 'Check Admin Password');
    } finally {
      if (delBtn) {
        delBtn.disabled = false;
        delBtn.textContent = 'Remove Avatar';
      }
    }
  }

  /**
   * Fetch and cache Settings status
   */
  async refreshSettingsStatus() {
    const cachedPass = sessionStorage.getItem('trophyvault_admin_pass') || '';
    const settings = await this.api.getSettings(cachedPass);
    if (!settings) return null;
    this.settingsCache = settings;

    if (settings.steam?.sync_in_progress) {
      this.setSteamSyncUiState(true);
      this.startSyncPolling();
    } else if (this.steamSyncActive) {
      this.setSteamSyncUiState(false);
    }

    if (settings.recomplauncher?.sync_in_progress) {
      this.recompLauncherSyncActive = true;
      this.startSyncPolling();
    }
    if (settings.cloudredirect?.sync_in_progress) {
      this.cloudRedirectSyncActive = true;
      this.startSyncPolling();
    }
    return settings;
  }

  /**
   * Update visual state of the Sync Steam button
   */
  setSteamSyncUiState(syncing) {
    this.steamSyncActive = syncing;
    if (this.dom.syncSteamBtn) {
      this.dom.syncSteamBtn.classList.toggle('syncing', syncing);
      this.dom.syncSteamBtn.disabled = syncing;
    }
    if (this.dom.syncSteamBtnText) {
      this.dom.syncSteamBtnText.textContent = syncing ? 'Syncing...' : 'Sync Steam';
    }
  }

  /**
   * Poll settings status while a background sync is active (SSE backup)
   */
  startSyncPolling() {
    if (this.syncPollTimer) return;
    let ticks = 0;
    this.syncPollTimer = setInterval(async () => {
      ticks += 1;
      const cachedPass = sessionStorage.getItem('trophyvault_admin_pass') || '';
      const settings = await this.api.getSettings(cachedPass);
      if (settings) {
        this.settingsCache = settings;
        const steamBusy = Boolean(settings.steam?.sync_in_progress);
        const rlBusy = Boolean(settings.recomplauncher?.sync_in_progress);
        const crBusy = Boolean(settings.cloudredirect?.sync_in_progress);

        if (!steamBusy && this.steamSyncActive) {
          this.setSteamSyncUiState(false);
          await this.loadData({ silent: true });
          if (settings.steam?.last_sync_status === 'ok') {
            this.showToast('Steam library synced!', settings.steam?.last_sync_message || '');
          } else if (settings.steam?.last_sync_status === 'error') {
            this.showToast('Steam sync failed', settings.steam?.last_sync_message || 'Check Settings');
          }
        }

        if (!rlBusy && this.recompLauncherSyncActive) {
          this.recompLauncherSyncActive = false;
          await this.loadData({ silent: true });
          if (settings.recomplauncher?.last_sync_status === 'ok') {
            this.showToast('RecompLauncher synced!', settings.recomplauncher?.last_sync_message || '');
          } else if (settings.recomplauncher?.last_sync_status === 'error') {
            this.showToast('RecompLauncher sync failed', settings.recomplauncher?.last_sync_message || 'Check Settings');
          }
        }

        if (!crBusy && this.cloudRedirectSyncActive) {
          this.cloudRedirectSyncActive = false;
          await this.loadData({ silent: true });
          if (settings.cloudredirect?.last_sync_status === 'ok') {
            this.showToast('CloudRedirect S3 synced!', settings.cloudredirect?.last_sync_message || '');
          } else if (settings.cloudredirect?.last_sync_status === 'error') {
            this.showToast('CloudRedirect sync failed', settings.cloudredirect?.last_sync_message || 'Check Settings');
          }
        }

        if (!steamBusy && !rlBusy && !crBusy) {
          clearInterval(this.syncPollTimer);
          this.syncPollTimer = null;
          return;
        }
      }
      if (ticks >= 60) {
        clearInterval(this.syncPollTimer);
        this.syncPollTimer = null;
        this.setSteamSyncUiState(false);
        this.recompLauncherSyncActive = false;
        this.cloudRedirectSyncActive = false;
      }
    }, 3000);
  }

  /**
   * Trigger non-blocking RecompLauncher sync on dashboard open or manual click
   */
  async triggerRecompLauncherAutoSync({ auto = true, force = false, password = '' } = {}) {
    try {
      const res = await this.api.syncRecompLauncher({ force, password });
      if (res.status === 'started' || res.status === 'in_progress') {
        this.recompLauncherSyncActive = true;
        this.startSyncPolling();
        if (!auto) {
          this.showToast('RecompLauncher sync started', 'Fetching tracked recomp games & trophies...');
        }
      } else if (res.status === 'cooldown' && !auto) {
        const secs = res.cooldown_remaining_secs || 0;
        const mins = Math.floor(secs / 60);
        const rem = secs % 60;
        const waitText = mins > 0 ? `${mins}m ${rem}s` : `${rem}s`;
        this.showToast('RecompLauncher sync on cooldown', `Next auto-sync in ${waitText} (use Settings for Force Sync).`);
      } else if (res.status === 'not_configured' && !auto) {
        this.showToast('RecompLauncher not configured', 'Enter your RecompLauncher username in Settings.');
      }
    } catch (err) {
      if (!auto) {
        this.showToast('RecompLauncher sync failed', err.message || 'Unknown error');
      }
    }
  }

  /**
   * Trigger non-blocking CloudRedirect RustFS S3 sync on dashboard open or manual click
   */
  async triggerCloudRedirectAutoSync({ auto = true, force = false, password = '' } = {}) {
    try {
      const res = await this.api.syncCloudRedirect({ force, password });
      if (res.status === 'started' || res.status === 'in_progress') {
        this.cloudRedirectSyncActive = true;
        this.startSyncPolling();
        if (!auto) {
          this.showToast('CloudRedirect sync started', 'Reading RustFS S3 stats & unlocking achievements...');
        }
      } else if (res.status === 'cooldown' && !auto) {
        const secs = res.cooldown_remaining_secs || 0;
        const mins = Math.floor(secs / 60);
        const rem = secs % 60;
        const waitText = mins > 0 ? `${mins}m ${rem}s` : `${rem}s`;
        this.showToast('CloudRedirect sync on cooldown', `Next auto-sync in ${waitText} (use Settings for Force Sync).`);
      } else if (res.status === 'not_configured' && !auto) {
        this.showToast('CloudRedirect S3 not configured', 'Configure RustFS S3 endpoint, bucket, account ID, and keys in Settings.');
      }
    } catch (err) {
      if (!auto) {
        this.showToast('CloudRedirect sync failed', err.message || 'Unknown error');
      }
    }
  }

  /**
   * Trigger non-blocking Steam sync on dashboard open/refresh or manual click
   */
  async triggerSteamAutoSync({ auto = true, force = false, password = '' } = {}) {
    try {
      const res = await this.api.syncSteam({ force, password });
      if (res.status === 'started' || res.status === 'in_progress') {
        this.setSteamSyncUiState(true);
        this.startSyncPolling();
        if (!auto) {
          this.showToast('Steam sync started', 'Fetching games & trophies in background...');
        }
      } else if (res.status === 'cooldown' && !auto) {
        const secs = res.cooldown_remaining_secs || 0;
        const mins = Math.floor(secs / 60);
        const rem = secs % 60;
        const waitText = mins > 0 ? `${mins}m ${rem}s` : `${rem}s`;
        this.showToast('Steam sync on cooldown', `Next auto-sync in ${waitText} (use Settings for Force Sync).`);
      } else if (res.status === 'not_configured' && !auto) {
        this.showToast('Steam API key missing', 'Configure your Steam API key in Settings.');
        this.openSettingsModal();
      }
    } catch (err) {
      if (!auto) {
        this.showToast('Steam sync failed', err.message || 'Unknown error');
      }
    }
  }

  /**
   * Open Admin-Protected Settings Modal
   */
  async openSettingsModal() {
    this.resetAvatarPreviewInSettings();

    const settings = (await this.refreshSettingsStatus()) || this.settingsCache;
    if (settings) {
      const profile = settings.profile || {};
      const steam = settings.steam || {};
      const rl = settings.recomplauncher || {};
      const cr = settings.cloudredirect || {};

      if (this.dom.settingsUsername) {
        this.dom.settingsUsername.value = profile.username ?? this.stats?.username ?? 'MohandL3G';
      }
      if (this.dom.settingsSlogan) {
        this.dom.settingsSlogan.value = profile.slogan ?? this.stats?.slogan ?? '';
      }
      if (this.dom.settingsSteamProfileUrl) {
        this.dom.settingsSteamProfileUrl.value = profile.steam_profile_url || '';
      }
      if (this.dom.settingsRecompLauncherUrl) {
        this.dom.settingsRecompLauncherUrl.value = profile.recomplauncher_profile_url || '';
      }

      if (this.dom.settingsSteamId) this.dom.settingsSteamId.value = steam.steam_id || '76561198423209668';
      if (this.dom.settingsCooldownSecs) this.dom.settingsCooldownSecs.value = steam.cooldown_secs ?? 300;

      if (this.dom.settingsSteamApiKey) {
        this.dom.settingsSteamApiKey.value = '';
        this.dom.settingsSteamApiKey.placeholder = steam.api_key_configured
          ? 'Configured (leave blank to keep existing key)'
          : 'Enter Steam Web API key';
      }

      if (this.dom.steamKeyStatusPill) {
        this.dom.steamKeyStatusPill.textContent = steam.api_key_configured ? 'CONFIGURED' : 'NOT CONFIGURED';
        this.dom.steamKeyStatusPill.className = `hud-status-pill ${steam.api_key_configured ? 'pill-ok' : 'pill-warn'}`;
      }

      if (this.dom.steamSyncMetaText) {
        const lastAt = steam.last_sync_at ? formatTrophyUnlockTime(steam.last_sync_at) : 'Never';
        const msg = steam.last_sync_message ? ` • ${steam.last_sync_message}` : '';
        this.dom.steamSyncMetaText.textContent = `Last sync: ${lastAt}${msg}`;
      }

      if (this.dom.settingsRlUsername) {
        this.dom.settingsRlUsername.value = rl.username || '';
      }
      if (this.dom.rlStatusPill) {
        this.dom.rlStatusPill.textContent = rl.configured ? 'CONFIGURED' : 'NOT CONFIGURED';
        this.dom.rlStatusPill.className = `hud-status-pill ${rl.configured ? 'pill-ok' : 'pill-warn'}`;
      }
      if (this.dom.rlSyncMetaText) {
        const lastAt = rl.last_sync_at ? formatTrophyUnlockTime(rl.last_sync_at) : 'Never';
        const msg = rl.last_sync_message ? ` • ${rl.last_sync_message}` : '';
        this.dom.rlSyncMetaText.textContent = `Last sync: ${lastAt}${msg}`;
      }

      if (this.dom.settingsCrEndpoint) {
        this.dom.settingsCrEndpoint.value = cr.endpoint || '';
        this.dom.settingsCrEndpoint.placeholder = (!cr.endpoint && cr.configured)
          ? 'Hidden (enter Admin Password & reopen to view)'
          : 'http://192.168.0.100:9000';
      }
      if (this.dom.settingsCrBucket) {
        this.dom.settingsCrBucket.value = cr.bucket || '';
        this.dom.settingsCrBucket.placeholder = (!cr.bucket && cr.configured)
          ? 'Hidden (admin auth required)'
          : 'cloudredirect';
      }
      if (this.dom.settingsCrAccountId) {
        this.dom.settingsCrAccountId.value = cr.account_id || '';
        this.dom.settingsCrAccountId.placeholder = (!cr.account_id && cr.configured)
          ? 'Hidden (admin auth required)'
          : '462943940';
      }
      if (this.dom.settingsCrAccessKey) {
        this.dom.settingsCrAccessKey.value = '';
        this.dom.settingsCrAccessKey.placeholder = cr.access_key_configured
          ? 'Configured (leave blank to keep existing key)'
          : 'Enter S3 access key';
      }
      if (this.dom.settingsCrSecretKey) {
        this.dom.settingsCrSecretKey.value = '';
        this.dom.settingsCrSecretKey.placeholder = cr.secret_key_configured
          ? 'Configured (leave blank to keep existing secret)'
          : 'Enter S3 secret key';
      }
      if (this.dom.crStatusPill) {
        this.dom.crStatusPill.textContent = cr.configured ? 'CONFIGURED' : 'NOT CONFIGURED';
        this.dom.crStatusPill.className = `hud-status-pill ${cr.configured ? 'pill-ok' : 'pill-warn'}`;
      }
      if (this.dom.crSyncMetaText) {
        const lastAt = cr.last_sync_at ? formatTrophyUnlockTime(cr.last_sync_at) : 'Never';
        const msg = cr.last_sync_message ? ` • ${cr.last_sync_message}` : '';
        this.dom.crSyncMetaText.textContent = `Last sync: ${lastAt}${msg}`;
      }
    } else {
      if (this.dom.settingsUsername) {
        this.dom.settingsUsername.value = this.stats?.username ?? 'MohandL3G';
      }
      if (this.dom.settingsSlogan) {
        this.dom.settingsSlogan.value = this.stats?.slogan ?? '';
      }
    }

    const cachedPass = sessionStorage.getItem('trophyvault_admin_pass');
    if (this.dom.settingsAdminPassword && cachedPass) {
      this.dom.settingsAdminPassword.value = cachedPass;
    }

    this.openModal(this.dom.settingsModal);
  }

  /**
   * Save Website Settings (Profile, Links, Avatar, Steam, RecompLauncher, CloudRedirect S3)
   */
  async saveSettings() {
    const password = this.dom.settingsAdminPassword?.value.trim();
    if (!password) {
      this.showToast('Admin Password required', 'Enter Admin Password to save settings.');
      this.dom.settingsAdminPassword?.focus();
      return;
    }

    const username = this.dom.settingsUsername?.value.trim() ?? '';
    const slogan = this.dom.settingsSlogan?.value.trim() ?? '';

    const payload = {
      username,
      slogan,
      steam_profile_url: this.dom.settingsSteamProfileUrl?.value.trim() ?? '',
      recomplauncher_profile_url: this.dom.settingsRecompLauncherUrl?.value.trim() ?? '',
      steam_id: this.dom.settingsSteamId?.value.trim() || '76561198423209668',
      steam_sync_cooldown_secs: Number(this.dom.settingsCooldownSecs?.value ?? 300),
      recomplauncher_username: this.dom.settingsRlUsername?.value.trim() ?? '',
      cloudredirect_s3_endpoint: this.dom.settingsCrEndpoint?.value.trim() ?? '',
      cloudredirect_s3_bucket: this.dom.settingsCrBucket?.value.trim() ?? '',
      cloudredirect_account_id: this.dom.settingsCrAccountId?.value.trim() ?? '',
    };

    const steamKey = this.dom.settingsSteamApiKey?.value.trim();
    if (steamKey) payload.steam_api_key = steamKey;

    const crAccessKey = this.dom.settingsCrAccessKey?.value.trim();
    if (crAccessKey) payload.cloudredirect_s3_access_key = crAccessKey;

    const crSecretKey = this.dom.settingsCrSecretKey?.value.trim();
    if (crSecretKey) payload.cloudredirect_s3_secret_key = crSecretKey;

    const btn = this.dom.settingsSaveBtn;
    if (btn) {
      btn.disabled = true;
      btn.textContent = 'Saving...';
    }

    try {
      // If user cropped a new avatar image, upload it alongside settings
      if (this.avatarBlobReady && this.dom.avatarCanvas) {
        const blob = await this.canvasToPngBlob(this.dom.avatarCanvas);
        await this.api.uploadAvatar(blob, password);
        this.avatarBlobReady = false;

        if (this.dom.personaAvatarImg) {
          this.dom.personaAvatarImg.src = `/api/avatar?t=${Date.now()}`;
          this.dom.personaAvatarImg.style.display = 'block';
          if (this.dom.personaInitial) this.dom.personaInitial.style.display = 'none';
        }
      }

      const updated = await this.api.updateSettings(payload, password);
      sessionStorage.setItem('trophyvault_admin_pass', password);
      this.settingsCache = updated;

      const savedUsername = updated?.profile?.username || username || 'MohandL3G';
      const savedSlogan = updated?.profile?.slogan ?? slogan;
      if (this.stats) {
        this.stats.username = savedUsername;
        this.stats.slogan = savedSlogan;
        this.stats.links = {
          steam_url: updated?.profile?.steam_profile_url || '',
          recomplauncher_url: updated?.profile?.recomplauncher_profile_url || '',
        };
      }
      this.renderHeaderAndHero();

      this.showToast('Settings saved', 'Configuration persisted to SQLite.');
      this.closeModal(this.dom.settingsModal);
      this.updateShareEmbedConfig();
    } catch (err) {
      this.showToast('Failed to save settings', err.message || 'Check Admin Password');
    } finally {
      if (btn) {
        btn.disabled = false;
        btn.textContent = 'Save Settings';
      }
    }
  }

  /**
   * Force immediate Steam sync from Settings Modal
   */
  async forceSyncFromSettingsModal() {
    const password = this.dom.settingsAdminPassword?.value.trim();
    if (!password) {
      this.showToast('Admin Password required', 'Enter Admin Password to force sync.');
      this.dom.settingsAdminPassword?.focus();
      return;
    }
    sessionStorage.setItem('trophyvault_admin_pass', password);
    this.closeModal(this.dom.settingsModal);
    await this.triggerSteamAutoSync({ auto: false, force: true, password });
  }

  /**
   * Force immediate RecompLauncher sync from Settings Modal
   */
  async forceSyncRecompLauncherFromSettingsModal() {
    const password = this.dom.settingsAdminPassword?.value.trim();
    if (!password) {
      this.showToast('Admin Password required', 'Enter Admin Password to force sync RecompLauncher.');
      this.dom.settingsAdminPassword?.focus();
      return;
    }
    sessionStorage.setItem('trophyvault_admin_pass', password);
    this.closeModal(this.dom.settingsModal);
    await this.triggerRecompLauncherAutoSync({ auto: false, force: true, password });
  }

  /**
   * Force immediate CloudRedirect RustFS S3 sync from Settings Modal
   */
  async forceSyncCloudRedirectFromSettingsModal() {
    const password = this.dom.settingsAdminPassword?.value.trim();
    if (!password) {
      this.showToast('Admin Password required', 'Enter Admin Password to force sync CloudRedirect.');
      this.dom.settingsAdminPassword?.focus();
      return;
    }
    sessionStorage.setItem('trophyvault_admin_pass', password);
    this.closeModal(this.dom.settingsModal);
    await this.triggerCloudRedirectAutoSync({ auto: false, force: true, password });
  }

  /**
   * XML / HTML string escaping helper
   */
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

// Instantiate and boot app on DOMContentLoaded
window.addEventListener('DOMContentLoaded', () => {
  const app = new TrophyVaultApp();
  app.init();
});
