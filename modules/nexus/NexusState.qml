import QtQuick
import Quickshell
import Quickshell.Bluetooth

QtObject {
    property ShellScreen screen
    property bool isWindow
    property bool animatingContainer
    property int currentPageIdx
    property list<int> subPageIdxStack
    property bool searchOpen
    property string searchText

    property string selectedWallpaperCategory
    property BluetoothDevice selectedBtDevice
    property DesktopEntry selectedApp
    property int editingVpnIndex: -1
    property string selectedNetworkSsid
    property string passwordSsid // network to ask the password of, for the add network page
    property string selectedEthernetInterface
    property bool networkDetailsFromSaved

    signal close
    signal moveWindow
    signal subPageOpened(idx: int)
    signal subPageClosed
    signal pageReloaded
    signal searchCleared

    function openSubPage(idx: int): void {
        subPageIdxStack.push(idx);
        subPageOpened(idx);
    }

    // Shows a page with the given sub-pages opened on top of it
    function goTo(page: int, stack: var): void {
        const reload = page === currentPageIdx;
        currentPageIdx = page;
        subPageIdxStack = stack;
        if (reload)
            pageReloaded();
    }

    function closeSubPage(): void {
        subPageClosed();
        subPageIdxStack.pop();
    }

    onCurrentPageIdxChanged: subPageIdxStack.length = 0
}
