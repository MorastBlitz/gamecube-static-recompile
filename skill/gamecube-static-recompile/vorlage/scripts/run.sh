#!/bin/sh
# Startet das Spiel: run.sh <iso>
cd "$(dirname "$0")/.."
exec launcher/build/@SLUG@ dol/main.dol "${1:?ISO fehlt}" --run
