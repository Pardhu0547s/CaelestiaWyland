pragma ComponentBehavior: Bound

import QtQuick
import Caelestia.Config
import Caelestia.I18n
import Caelestia.Scheme
import qs.components
import qs.components.controls
import qs.modules.nexus

ListView {
    id: root

    required property NexusState nState

    readonly property list<var> results: {
        const words = nState.searchText.toLowerCase().split(/\s+/).filter(w => w);
        if (words.length === 0)
            return [];

        const pages = PageRegistry.pages.map((p, i) => ({
                    label: p.label,
                    description: p.description,
                    page: i,
                    stack: []
                }));
        const found = [];
        for (const entry of [...pages, ...SearchIndex.entries]) {
            const label = entry.label.toLowerCase();
            const all = `${label} ${entry.description} ${PageRegistry.pages[entry.page].label}`.toLowerCase();
            if (!words.every(w => all.includes(w)))
                continue;
            // Matches in the name come first, then those at the start of a word
            const rank = words.every(w => label.includes(w)) ? (label.startsWith(words[0]) ? 0 : 1) : 2;
            found.push({
                entry,
                rank
            });
        }
        return found.sort((a, b) => a.rank - b.rank).slice(0, 40).map(f => f.entry);
    }

    function open(entry: var): void {
        nState.goTo(entry.page, entry.stack);
        nState.searchCleared();
    }

    function openFirst(): void {
        if (results.length > 0)
            open(results[0]);
    }

    clip: true
    spacing: Tokens.spacing.extraSmall / 2
    model: results
    onResultsChanged: positionViewAtBeginning()

    delegate: StyledRect {
        id: item

        required property var modelData
        required property int index

        width: ListView.view.width
        implicitHeight: column.implicitHeight + Tokens.padding.medium * 2
        color: Colours.layer(Colours.palette.surfaceContainerHigh, 2)
        topLeftRadius: index === 0 ? Tokens.rounding.extraLarge : Tokens.rounding.extraSmall
        topRightRadius: topLeftRadius
        bottomLeftRadius: index === root.count - 1 ? Tokens.rounding.extraLarge : Tokens.rounding.extraSmall
        bottomRightRadius: bottomLeftRadius

        StateLayer {
            onClicked: root.open(item.modelData)
        }

        Column {
            id: column

            anchors.left: parent.left
            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            anchors.margins: Tokens.padding.largeIncreased

            StyledText {
                width: parent.width
                text: item.modelData.label
                font: Tokens.font.body.medium
                elide: Text.ElideRight
            }

            StyledText {
                width: parent.width
                text: {
                    const page = PageRegistry.pages[item.modelData.page].label;
                    const desc = item.modelData.description;
                    return desc && page !== item.modelData.label && desc !== page ? `${page} · ${desc}` : desc || page;
                }
                color: Colours.palette.onSurfaceVariant
                font: Tokens.font.label.small
                elide: Text.ElideRight
            }
        }
    }

    StyledText {
        anchors.top: parent.top
        anchors.topMargin: Tokens.padding.large
        anchors.horizontalCenter: parent.horizontalCenter
        visible: root.count === 0
        text: Tr.tr("No settings found")
        color: Colours.palette.onSurfaceVariant
        font: Tokens.font.body.medium
    }
}
