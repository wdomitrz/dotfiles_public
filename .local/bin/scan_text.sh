#!/usr/bin/env sh
flameshot gui --raw | tesseract stdin stdout | copy
