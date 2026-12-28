#!/bin/sh
# Startet das Spiel wie die App. Mit run.sh <iso> gelten Speicherkarte und Einstellungen im Projektordner statt der eigenen (für Tests).
cd "$(dirname "$0")/.."
exec launcher/build/@SLUG@ ${1:+"$1" --run}
