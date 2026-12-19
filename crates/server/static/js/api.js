/**
 * TrophyVault Web Showcase - API Client Module
 * Multi-user REST client using HttpOnly cookie sessions and scoped /api/u/{username} routes.
 */

export class TrophyVaultApi {
  constructor(baseUrl = '') {
    this.baseUrl = baseUrl;
  }

  userPrefix(username = '') {
    const clean = (username || '').trim();
    return clean ? `/api/u/${encodeURIComponent(clean)}` : '/api';
  }

  async requestJson(path, options = {}) {
    const res = await fetch(`${this.baseUrl}${path}`, {
      credentials: 'same-origin',
      cache: 'no-store',
      ...options,
      headers: {
        'Accept': 'application/json',
        ...(options.headers || {})
      }
    });
    const data = await res.json().catch(() => null);
    if (!res.ok) {
      throw new Error(data?.message || `HTTP ${res.status}`);
    }
    return data;
  }

  async getHealth() {
    try {
      return await this.requestJson('/api/health');
    } catch (err) {
      console.warn('[TrophyVaultApi] getHealth failed:', err);
      return null;
    }
  }

  async getAuthMe() {
    try {
      return await this.requestJson('/api/auth/me');
    } catch (err) {
      console.warn('[TrophyVaultApi] getAuthMe failed:', err);
      return { setup_required: false, registration_mode: 'closed', default_username: '', user: null };
    }
  }

  async setupAdmin(payload) {
    return await this.requestJson('/api/auth/setup', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload)
    });
  }

  async login(payload) {
    return await this.requestJson('/api/auth/login', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload)
    });
  }

  async register(payload) {
    return await this.requestJson('/api/auth/register', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload)
    });
  }

  async logout() {
    return await this.requestJson('/api/auth/logout', { method: 'POST' });
  }

  async changePassword(payload) {
    return await this.requestJson('/api/auth/password', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload)
    });
  }

  async manageApiKey(action = 'rotate') {
    return await this.requestJson('/api/auth/api-key', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ action })
    });
  }

  async getPublicUsers() {
    try {
      const data = await this.requestJson('/api/users');
      return Array.isArray(data) ? data : [];
    } catch (err) {
      console.warn('[TrophyVaultApi] getPublicUsers failed:', err);
      return [];
    }
  }

  async getStats(username = '') {
    try {
      return await this.requestJson(`${this.userPrefix(username)}/stats`);
    } catch (err) {
      console.warn('[TrophyVaultApi] getStats failed:', err);
      return null;
    }
  }

  async getGames(username = '') {
    try {
      const data = await this.requestJson(`${this.userPrefix(username)}/games`);
      return Array.isArray(data) ? data : (data?.games || []);
    } catch (err) {
      console.warn('[TrophyVaultApi] getGames failed:', err);
      return [];
    }
  }

  async getGameTrophies(gameId, username = '') {
    const path = `${this.userPrefix(username)}/games/${encodeURIComponent(gameId)}/trophies`;
    return await this.requestJson(path);
  }

  async uploadAvatar(blob) {
    return await this.requestJson('/api/avatar', {
      method: 'POST',
      headers: { 'Content-Type': 'image/png' },
      body: blob
    });
  }

  async deleteAvatar() {
    return await this.requestJson('/api/avatar', { method: 'DELETE' });
  }

  async getSettings(username = '') {
    try {
      const qs = username ? `?user=${encodeURIComponent(username)}` : '';
      return await this.requestJson(`/api/settings${qs}`);
    } catch (err) {
      console.warn('[TrophyVaultApi] getSettings failed:', err);
      return null;
    }
  }

  async updateSettings(payload) {
    return await this.requestJson('/api/settings', {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload)
    });
  }

  async purgeLibrary() {
    return await this.requestJson('/api/purge', { method: 'POST' });
  }

  buildSyncQuery({ force = false, username = '' } = {}) {
    const params = new URLSearchParams();
    if (force) params.set('force', 'true');
    if (username) params.set('user', username);
    const str = params.toString();
    return str ? `?${str}` : '';
  }

  async syncSteam({ force = false, username = '' } = {}) {
    return await this.requestJson(`/api/sync/steam${this.buildSyncQuery({ force, username })}`, {
      method: 'POST'
    });
  }

  async triggerRecompLauncherSync({ force = false, username = '' } = {}) {
    return await this.requestJson(`/api/sync/recomplauncher${this.buildSyncQuery({ force, username })}`, {
      method: 'POST'
    });
  }

  async syncCloudRedirect({ force = false, username = '' } = {}) {
    return await this.requestJson(`/api/sync/cloudredirect${this.buildSyncQuery({ force, username })}`, {
      method: 'POST'
    });
  }

  async syncRecompLauncher(opts = {}) {
    return this.triggerRecompLauncherSync(opts);
  }

  // Server Admin endpoints
  async getAdminSettings() {
    return await this.requestJson('/api/admin/settings');
  }

  async updateAdminSettings(payload) {
    return await this.requestJson('/api/admin/settings', {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload)
    });
  }

  async listAdminUsers() {
    return await this.requestJson('/api/admin/users');
  }

  async createAdminUser(payload) {
    return await this.requestJson('/api/admin/users', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload)
    });
  }

  async updateAdminUser(id, payload) {
    return await this.requestJson(`/api/admin/users/${encodeURIComponent(id)}`, {
      method: 'PATCH',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload)
    });
  }

  async deleteAdminUser(id) {
    return await this.requestJson(`/api/admin/users/${encodeURIComponent(id)}`, {
      method: 'DELETE'
    });
  }

  async listInvites() {
    return await this.requestJson('/api/admin/invites');
  }

  async createInvite(payload) {
    return await this.requestJson('/api/admin/invites', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload)
    });
  }

  async deleteInvite(id) {
    return await this.requestJson(`/api/admin/invites/${encodeURIComponent(id)}`, {
      method: 'DELETE'
    });
  }
}

export function formatPlaytime(minutes) {
  if (!minutes || minutes <= 0) return '0h 0m';
  const h = Math.floor(minutes / 60);
  const m = Math.floor(minutes % 60);
  return `${h}h ${m}m`;
}

export function getOvrTier(score) {
  if (score >= 95) return 'S-TIER • ELITE';
  if (score >= 85) return 'A-TIER • MASTER';
  if (score >= 70) return 'B-TIER • EXPERT';
  if (score >= 50) return 'C-TIER • HUNTER';
  return 'D-TIER • ROOKIE';
}

export function cleanGameTitle(name = '') {
  if (!name) return '';
  return name.replace(/\s*\((?:Steam|Steam Version|LuaTools)\)/gi, '').trim();
}

export function normalizePlatform(platform = '', source = '') {
  const p = (platform || '').toLowerCase();
  const s = (source || '').toLowerCase();
  if (
    s === 'recomplauncher' ||
    p.includes('recomp') ||
    p.includes('decomp') ||
    p.includes('wii u') ||
    p.includes('wiiu') ||
    p.includes('n64') ||
    p.includes('ps4') ||
    p.includes('gamecube') ||
    p.includes('xbox 360')
  ) {
    return 'Recomp';
  }
  if (s === 'cloudredirect' || p.includes('steam') || p.includes('luatools') || p.includes('stplug')) return 'Steam';
  return platform || 'Steam';
}

export function sanitizeHttpUrl(raw = '') {
  if (!raw || typeof raw !== 'string') return '';
  const trimmed = raw.trim();
  try {
    const parsed = new URL(trimmed);
    if (parsed.protocol === 'http:' || parsed.protocol === 'https:') {
      return parsed.href;
    }
  } catch (_) {}
  return '';
}

export function generateFallbackBanner(title = 'Game', platform = 'PC') {
  const safeTitle = (title || 'Game').replace(/[<>&"']/g, '');
  const safePlat = (platform || 'PC').replace(/[<>&"']/g, '');
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="460" height="215" viewBox="0 0 460 215">
    <defs>
      <linearGradient id="g" x1="0%" y1="0%" x2="100%" y2="100%">
        <stop offset="0%" stop-color="#0c1626"/>
        <stop offset="100%" stop-color="#161b22"/>
      </linearGradient>
      <pattern id="grid" width="20" height="20" patternUnits="userSpaceOnUse">
        <path d="M 20 0 L 0 0 0 20" fill="none" stroke="rgba(0, 240, 255, 0.05)" stroke-width="1"/>
      </pattern>
    </defs>
    <rect width="100%" height="100%" fill="url(#g)"/>
    <rect width="100%" height="100%" fill="url(#grid)"/>
    <rect x="2" y="2" width="456" height="211" fill="none" stroke="rgba(0, 240, 255, 0.2)" stroke-width="1.5" rx="6"/>
    <text x="24" y="115" font-family="-apple-system, sans-serif" font-weight="900" font-size="22" fill="#f0f6fc">${safeTitle.slice(0, 32)}</text>
    <text x="24" y="145" font-family="-apple-system, sans-serif" font-weight="700" font-size="12" fill="#00f0ff" letter-spacing="1.5">${safePlat.toUpperCase()}</text>
  </svg>`;
  return `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`;
}
