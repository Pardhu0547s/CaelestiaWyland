pragma Singleton

import QtQuick
import qs.services

/**
 * Connecting to wireless networks, for the bar and the settings.
 */
QtObject {
    /**
     * Connects to a network. Another one is left by NetworkManager once this is possible.
     *
     * @param network The access point to connect to
     * @param onPasswordNeeded Called with the network when it needs a password that is not saved
     * @param onDone Called with the result of any attempt that was made
     */
    function connect(network, onPasswordNeeded, onDone): void {
        if (needsPassword(network) && !Nmcli.hasSavedProfile(network.ssid)) {
            onPasswordNeeded(network);
            return;
        }

        Nmcli.connectToNetwork(network.ssid, "", network.bssid, result => {
            onDone(result);
            if (result.needsPassword)
                onPasswordNeeded(network);
        });
    }

    /**
     * Connects with a password. The network is only kept if that works, or if it was saved before.
     *
     * @param onDone Called with the result
     */
    function connectWithPassword(network, password, onDone): void {
        const ssid = network.ssid;
        const isNew = !Nmcli.hasSavedProfile(ssid);
        Nmcli.connectToNetwork(ssid, password, network.bssid, result => {
            if (!result.success && isNew)
                Nmcli.forgetNetwork(ssid);
            onDone(result);
        });
    }

    // Open networks, also those that encrypt (OWE), need none. NetworkManager asks for what
    // those of companies (802.1X) need.
    function needsPassword(network): bool {
        return /WPA|WEP/.test(network.security) && !network.security.includes("802.1X");
    }
}
