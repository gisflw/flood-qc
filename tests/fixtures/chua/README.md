# Chua consumer fixture

`inmet-2025-a001.csv` is the two-row INMET automatic station fixture from
[sigflw/chua at af3300b](https://github.com/sigflw/chua/blob/af3300beb525955dc60c40845cc3841fcf0a8903/tests/fixtures/inmet-2025-a001.csv).
The integration test calls Chua's saved-file parser to establish the actual dataset
shape, then changes rainfall values for QC, missingness and replay cases. This
qualifies consumption of that parser's output, not live provider acquisition or
hydrological accuracy.
