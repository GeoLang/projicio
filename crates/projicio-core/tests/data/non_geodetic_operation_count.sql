WITH operations AS (
  SELECT auth_name, code, source_crs_auth_name, source_crs_code, target_crs_auth_name, target_crs_code FROM helmert_transformation WHERE deprecated = 0
  UNION ALL SELECT auth_name, code, source_crs_auth_name, source_crs_code, target_crs_auth_name, target_crs_code FROM grid_transformation WHERE deprecated = 0
  UNION ALL SELECT auth_name, code, source_crs_auth_name, source_crs_code, target_crs_auth_name, target_crs_code FROM other_transformation WHERE deprecated = 0 AND method_auth_name = 'EPSG'
  UNION ALL SELECT auth_name, code, source_crs_auth_name, source_crs_code, target_crs_auth_name, target_crs_code FROM concatenated_operation WHERE deprecated = 0
),
held AS (
  SELECT * FROM operations
  WHERE auth_name = 'EPSG'
     OR (auth_name = 'PROJ' AND source_crs_auth_name = 'EPSG' AND target_crs_auth_name = 'EPSG'
         AND NOT EXISTS (
           SELECT 1 FROM concatenated_operation_step step
           JOIN other_transformation step_operation ON step_operation.auth_name = step.step_auth_name AND step_operation.code = step.step_code
           WHERE step.operation_auth_name = operations.auth_name AND step.operation_code = operations.code
             AND step_operation.method_auth_name <> 'EPSG'
         ))
),
classified AS (
  SELECT held.*,
    EXISTS (SELECT 1 FROM geodetic_crs WHERE geodetic_crs.auth_name = source_crs_auth_name AND geodetic_crs.code = source_crs_code)
    AND EXISTS (SELECT 1 FROM geodetic_crs WHERE geodetic_crs.auth_name = target_crs_auth_name AND geodetic_crs.code = target_crs_code) AS geodetic
  FROM held
)
SELECT count(*) FROM classified operation
WHERE NOT operation.geodetic
  AND NOT EXISTS (
    SELECT 1 FROM concatenated_operation_step step
    JOIN classified parent ON parent.auth_name = step.operation_auth_name AND parent.code = step.operation_code
    WHERE parent.geodetic AND step.step_auth_name = operation.auth_name AND step.step_code = operation.code
  );
