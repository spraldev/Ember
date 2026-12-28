#!/bin/sh
# published reports and slides used as evidence
# not redistributed so raw/ stays git-ignored
. "$(dirname "$0")/common.sh"
fetch "https://tetcoalition.org/wp-content/uploads/2015/03/RITIS-UG-Web-Mtg-02-06-25-Slides.pdf" "$RAW/ritis/slides.pdf"
fetch "https://inrix.com/blog/learning-from-the-palisades-fire-how-data-can-save-lives-in-the-next-evacuation/" "$RAW/ritis/inrix_blog.html"
fetch "https://www.auditor.ca.gov/reports/2025-114/" "$RAW/auditor/2025-114.html"
fetch "https://lafd.org/sites/default/files/pdf_files/Palisades_AARR_10_08_2025_final.pdf" "$RAW/timelines/lafd_aarr.pdf"
fetch "https://www.lapdpolicecom.lacity.org/110425/BPC_25-305x.pdf" "$RAW/timelines/lapd_aar.pdf"
fetch "https://fsri.org/research-update/southern-california-fires-timeline-report" "$RAW/timelines/fsri_timeline_page.html"
fetch "https://lacounty.gov/aar/" "$RAW/timelines/lacounty_aar_page.html"
# FSRI / UL Research Institutes, figshare, CC BY-SA 4.0
fetch "https://ndownloader.figshare.com/files/59702078" "$RAW/timelines/fsri_phase1.pdf"
fetch "https://ndownloader.figshare.com/files/71156919" "$RAW/timelines/fsri_phase2.pdf"
