import GLib from 'gi://GLib';

export function panelIconPath(extensionPath) {
    const packaged = `${extensionPath}/remote-gpu-panel.png`;
    if (GLib.file_test(packaged, GLib.FileTest.IS_REGULAR))
        return packaged;
    return `${extensionPath}/icons/remote-gpu-panel.png`;
}

export function newServerId(existingIds) {
    let idx = 1;
    while (existingIds.has(`server-${idx}`))
        idx++;
    return `server-${idx}`;
}

export function normalizeServer(raw, fallbackId = 'server-1') {
    const id = String(raw?.id ?? '').trim() || fallbackId;
    const primaryHost = String(raw?.primaryHost ?? '').trim();
    const fallbackHost = String(raw?.fallbackHost ?? '').trim();
    const displayName = String(raw?.displayName ?? '').trim() || primaryHost || 'Remote GPU';
    return {id, displayName, primaryHost, fallbackHost};
}

export function serverLabel(server) {
    if (server.primaryHost && server.primaryHost !== server.displayName)
        return `${server.displayName} (${server.primaryHost})`;
    return server.displayName;
}

export function normalizeServers(rawServers) {
    const list = Array.isArray(rawServers) && rawServers.length ? rawServers : [{}];
    const seen = new Set();
    const servers = [];
    for (const item of list) {
        let candidate = normalizeServer(item, newServerId(seen));
        if (seen.has(candidate.id))
            candidate = {...candidate, id: newServerId(seen)};
        seen.add(candidate.id);
        servers.push(candidate);
    }
    return servers;
}

export function parseServers(settings) {
    const rawJson = settings.get_string('servers-json').trim();
    if (rawJson) {
        try {
            const parsed = JSON.parse(rawJson);
            if (Array.isArray(parsed) && parsed.length)
                return normalizeServers(parsed);
        } catch {
            // Fall back to legacy single-server keys when JSON is malformed.
        }
    }
    return normalizeServers([{
        id: 'server-1',
        displayName: settings.get_string('display-name'),
        primaryHost: settings.get_string('primary-host'),
        fallbackHost: settings.get_string('fallback-host'),
    }]);
}

export function saveServers(settings, rawServers, activeId) {
    const servers = normalizeServers(rawServers);
    const active = servers.find(s => s.id === activeId) ?? servers[0];
    settings.set_string('servers-json', JSON.stringify(servers));
    settings.set_string('active-server-id', active.id);
    settings.set_string('display-name', active.displayName);
    settings.set_string('primary-host', active.primaryHost);
    settings.set_string('fallback-host', active.fallbackHost);
    return {servers, activeServerId: active.id, activeServer: active};
}

export function selectServer(settings, serverId) {
    const servers = parseServers(settings);
    const active = servers.find(s => s.id === serverId) ?? servers[0];
    return saveServers(settings, servers, active.id);
}

export function readConfig(settings) {
    const servers = parseServers(settings);
    const requestedId = settings.get_string('active-server-id').trim();
    const active = servers.find(s => s.id === requestedId) ?? servers[0];
    return {
        servers,
        activeServerId: active.id,
        activeServer: active,
        displayName: active.displayName,
        primaryHost: active.primaryHost,
        fallbackHost: active.fallbackHost,
        sshConfigPath: settings.get_string('ssh-config-path').trim(),
        sshExecutable: settings.get_string('ssh-executable').trim(),
        refreshInterval: settings.get_int('refresh-interval'),
        batteryInterval: settings.get_int('battery-interval'),
        powerAware: settings.get_boolean('power-aware'),
    };
}
