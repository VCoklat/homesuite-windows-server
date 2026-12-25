#!/bin/sh
# Fetches the newest version. Stop HomeSuite first. Data, settings and backups are not touched.
cd "$(dirname "$0")" && exec ./HomeSuite-Server --update
