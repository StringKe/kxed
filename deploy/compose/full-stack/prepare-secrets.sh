#!/bin/sh
case $0 in */*) here=${0%/*} ;; *) here=. ;; esac
exec "$here/../prepare-secrets.sh" full-stack
